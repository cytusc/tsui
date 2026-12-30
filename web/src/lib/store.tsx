import { createContext, useCallback, useContext, useEffect, useMemo, useRef, useState, type ReactNode } from 'react'
import * as api from './api'
import { notify } from './toast'

export type Key = 'status' | 'connections' | 'names' | 'logs' | 'fields' | 'provider' | 'nodes' | 'events' | 'domains'

export interface Rates {
  down: number
  up: number
}

export interface Feed {
  connections: api.Conn[]
  names: api.DnsDecision[]
  namesEnabled: boolean | undefined
  domainsByAddress: ReadonlyMap<string, readonly string[]>
}

interface Store {
  status: api.Status | null
  pilot: boolean
  fields: api.Fields | null
  provider: api.Provider | null
  nodes: api.NodeInfo[]
  errors: Partial<Record<Key, string>>
  busy: boolean
  online: boolean
  setupRequired: boolean
  intervalSec: number
  rates: Rates
  rateHistory: Rates[]
  lastUpdated: string
  gatewayMode: boolean
  pendingChanges: string[]
  restarting: boolean
  restartNeedsAdmin: boolean
  savedEdits: Record<string, string | boolean>
  acceptSavedEdits: (edits: api.FieldChange[]) => void
  nodesProbing: boolean
  nodesProbed: boolean
  probeProgress: { round: number; total: number } | null
  probingNode: { name: string; round: number; total: number } | null
  probedAt: string
  probedAtMs: number
  logs: { level: string; text: string }[]
  dns: api.DnsPanel | null
  dnsBusy: boolean
  setDns: (d: api.DnsPanel | null) => void
  setDnsBusy: (b: boolean) => void
  refresh: (keys: Key[], watch?: boolean) => Promise<void>
  duringKernelChange: <T>(job: () => Promise<T>) => Promise<T>
  reloadConfig: () => Promise<boolean>
  gatewayTools: boolean
  localConfig: boolean
  events: api.GatewayEvent[]
  probeNodes: (force?: boolean) => Promise<void>
  probeNode: (name: string) => Promise<void>
  runBusy: <T>(job: () => Promise<T>) => Promise<T>
  setIntervalSec: (s: number) => void
}

/**
 * 外壳真正需要的那三项（刷新函数与两个极少变化的开关）。整个 store 每 2 秒随 status 轮询换一次
 * 新对象；外壳（App.tsx 的 Shell）若订阅整个 store，就会跟着每 tick 全量重渲染并连带当前页面，
 * 而它实际不读任何高频字段。拆出这份小 context 后，外壳只在 refresh/开关真变了时才重渲染。
 */
export type StoreMeta = Pick<Store, 'refresh' | 'gatewayMode' | 'gatewayTools' | 'pilot'>
const MetaCtx = createContext<StoreMeta | null>(null)

const Ctx = createContext<Store | null>(null)
const FeedCtx = createContext<Feed | null>(null)

const SENSITIVE = ['://', 'password', 'token', 'authorization', 'secret', 'api_key']

export function redactLog(line: string): string {
  const l = line.toLowerCase()
  return SENSITIVE.some((k) => l.includes(k)) ? '[含地址或凭据的日志已隐藏]' : line
}

export function levelOf(line: string): 'error' | 'warn' | 'info' {
  const l = line.toLowerCase()
  if (['error', 'fail', 'timeout', 'fatal'].some((k) => l.includes(k))) return 'error'
  if (l.includes('warn')) return 'warn'
  return 'info'
}

export function bytes(n: number): string {
  let x = n
  for (const unit of ['B', 'KiB', 'MiB', 'GiB', 'TiB']) {
    if (x < 1024 || unit === 'TiB') return `${x.toFixed(1)} ${unit}`
    x /= 1024
  }
  return `${x} TiB`
}

export function bytesShort(n: number): string {
  if (n < 1024) return `${Math.round(n)} B`
  let x = n / 1024
  const units = ['KiB', 'MiB', 'GiB', 'TiB']
  for (const u of units) {
    if (x < 1024 || u === 'TiB') return `${x < 10 ? x.toFixed(1) : Math.round(x)} ${u}`
    x /= 1024
  }
  return `${x.toFixed(1)} TiB`
}

const HISTORY = 60
const DOMAIN_TTL_MS = 5 * 60_000

function sameEvents(a: api.GatewayEvent[], b: api.GatewayEvent[]): boolean {
  if (a.length !== b.length) return false
  for (let i = 0; i < a.length; i++) {
    if (a[i].time !== b[i].time || a[i].text !== b[i].text) return false
  }
  return true
}

function sameConnections(a: api.Conn[], b: api.Conn[]): boolean {
  if (a.length !== b.length) return false
  for (let i = 0; i < a.length; i++) {
    const x = a[i]
    const y = b[i]
    if (
      x.proto !== y.proto ||
      x.remote !== y.remote ||
      x.domain !== y.domain ||
      x.app !== y.app ||
      x.pid !== y.pid ||
      x.local !== y.local
    ) {
      return false
    }
  }
  return true
}

function sameNames(a: api.DnsDecision[], b: api.DnsDecision[]): boolean {
  if (a.length !== b.length) return false
  for (let i = 0; i < a.length; i++) {
    const x = a[i]
    const y = b[i]
    if (
      x.type !== y.type ||
      x.name !== y.name ||
      x.verdict !== y.verdict ||
      x.by !== y.by ||
      x.at !== y.at ||
      x.count !== y.count ||
      x.lane !== y.lane ||
      x.site !== y.site ||
      x.asked !== y.asked ||
      x.client !== y.client ||
      x.mac !== y.mac ||
      x.addrs.length !== y.addrs.length
    ) {
      return false
    }
    for (let j = 0; j < x.addrs.length; j++) {
      if (x.addrs[j] !== y.addrs[j]) return false
    }
  }
  return true
}


interface LastGoodNode {
  rtt: number
  misses: number
}

function finalizeNode(node: api.NodeInfo, lastGood: Map<string, LastGoodNode>): api.NodeInfo {
  if (node.ok && node.rtt_ms != null) {
    lastGood.set(node.id ?? node.name, { rtt: node.rtt_ms, misses: 0 })
    return { ...node, probe: 'ok' as const, last_rtt_ms: null }
  }
  const last = lastGood.get(node.id ?? node.name)
  if (last) {
    last.misses += 1
    if (last.misses < 2) {
      return { ...node, ok: false, probe: 'flaky' as const, last_rtt_ms: last.rtt }
    }
    lastGood.delete(node.id ?? node.name)
    return { ...node, ok: false, probe: 'down' as const, last_rtt_ms: last.rtt }
  }
  return { ...node, ok: false, probe: 'down' as const }
}

export function StoreProvider({ children }: { children: ReactNode }) {
  const [status, setStatus] = useState<api.Status | null>(null)
  const [pilot, setPilot] = useState(false)
  const pilotRef = useRef(false)
  const kernelGeneration = useRef(0)
  const kernelChanging = useRef(false)
  const [connections, setConnections] = useState<api.Conn[]>([])
  const [names, setNames] = useState<api.DnsDecision[]>([])
  const [namesEnabled, setNamesEnabled] = useState<boolean>()
  const [domainsByAddress, setDomainsByAddress] = useState<ReadonlyMap<string, readonly string[]>>(() => new Map())
  const domainCache = useRef(new Map<string, Map<string, number>>())
  const domainsStale = useRef(false)
  const namesRef = useRef<api.DnsDecision[]>([])
  const [fields, setFields] = useState<api.Fields | null>(null)
  const [provider, setProvider] = useState<api.Provider | null>(null)
  const [nodes, setNodes] = useState<api.NodeInfo[]>([])
  const [probedAt, setProbedAt] = useState('')
  const [probedAtMs, setProbedAtMs] = useState(0)
  const [errors, setErrors] = useState<Partial<Record<Key, string>>>({})
  const [busy, setBusy] = useState(false)
  const busyRef = useRef(false)
  const [online, setOnline] = useState(false)
  const nodesProbed = online && Boolean(probedAt)
  const [setupRequired, setSetupRequired] = useState(false)
  const [gatewayTools, setGatewayTools] = useState(false)
  const [localConfig, setLocalConfig] = useState(false)
  const [restartNeedsAdmin, setRestartNeedsAdmin] = useState(false)
  const [events, setEvents] = useState<api.GatewayEvent[]>([])
  useEffect(() => {
    void api
      .readHost()
      .then((host) => {
        setGatewayTools(host.gateway)
        setGatewayMode(host.gatewayMode)
        setLocalConfig(host.local)
        setRestartNeedsAdmin(host.restartNeedsAdmin)
      })
      .catch(() => {
        setGatewayTools(false)
        setGatewayMode(false)
        setLocalConfig(false)
      })
  }, [])
  const [intervalSec, setIntervalSecState] = useState(() => {
    try {
      const v = Number(sessionStorage.getItem('tsu.interval'))
      if (Number.isInteger(v) && v >= 1 && v <= 10) return v
    } catch {
      /* ignore */
    }
    return 2
  })
  const [rates, setRates] = useState<Rates>({ down: 0, up: 0 })
  const [rateHistory, setRateHistory] = useState<Rates[]>([])
  const [lastUpdated, setLastUpdated] = useState('')
  const [gatewayMode, setGatewayMode] = useState(false)
  const [pendingChanges, setPendingChanges] = useState<string[]>([])
  const [restarting, setRestarting] = useState(false)
  const [savedEdits, setSavedEdits] = useState<Store['savedEdits']>({})
  const savedRevision = useRef(0)
  const applying = useRef<{ from: string; controller: AbortController } | null>(null)
  const seenRuntime = useRef<string | undefined>(undefined)
  const seenVersion = useRef<string | undefined>(undefined)
  const pendingRuntime = useRef<string | undefined>(undefined)
  const acceptSavedEdits = useCallback((edits: api.FieldChange[]) => {
    savedRevision.current++
    setSavedEdits((previous) => ({ ...previous, ...Object.fromEntries(edits.map(({ field, value }) => [field, value])) }))
  }, [])
  const [nodesProbing, setNodesProbing] = useState(false)
  const [probeProgress, setProbeProgress] = useState<{ round: number; total: number } | null>(null)
  const [probingNode, setProbingNode] = useState<{ name: string; round: number; total: number } | null>(null)
  const [logs, setLogs] = useState<{ level: string; text: string }[]>([])
  const [dns, setDns] = useState<api.DnsPanel | null>(null)
  const [dnsBusy, setDnsBusy] = useState(false)

  const sample = useRef<{ t: number; down: number; up: number; runtime?: string; dropped?: boolean } | null>(null)
  const logNext = useRef(0)
  const pending = useRef(new Map<Key, Promise<void>>())
  const measurements = useRef(new Map<string, {time:number, node:api.NodeInfo}>())
  const probeSequence = useRef(0)
  const probeInFlight = useRef<Promise<void> | null>(null)
  const lastGood = useRef(new Map<string, LastGoodNode>())
  const view = useRef<Key[]>(['status'])

  const clearError = useCallback((key: Key) => {
    setErrors((e) => (e[key] === undefined ? e : { ...e, [key]: undefined }))
  }, [])

  const invalidateProbes = useCallback(() => {
    probeSequence.current++
    probeInFlight.current = null
    setNodesProbing(false)
    setProbeProgress(null)
    setProbingNode(null)
  }, [])
  const loadKey = useCallback(async (k: Key) => {
    const generation = kernelGeneration.current
    try {
      switch (k) {
        case 'status': {
          const s = await api.readStatus()
          if (generation !== kernelGeneration.current) return
          const nextPilot = s.kernel === 'tsu-lab'
          const runtimeChanged = Boolean(seenRuntime.current && s.runtime && s.runtime !== seenRuntime.current)
          const versionChanged = Boolean(seenVersion.current && s.version && seenVersion.current !== s.version)
          if (s.version) seenVersion.current = s.version
          if (nextPilot !== pilotRef.current || versionChanged || runtimeChanged) {
            measurements.current.clear()
            pilotRef.current = nextPilot
            setPilot(nextPilot)
            kernelGeneration.current++
            invalidateProbes()
            domainCache.current.clear()
            namesRef.current = []
            setNames([])
            setNamesEnabled(undefined)
            setDomainsByAddress(new Map())
            setFields(null)
            setConnections([])
            const sequence = probeSequence.current
            void api.listNodes().then(list => {
              if (sequence === probeSequence.current && generation + 1 === kernelGeneration.current && !probeInFlight.current) setNodes(list ?? [])
            }).catch(() => {})
            setLogs([])
            logNext.current = 0
            setRateHistory([])
            setProvider(null)
            setRates({ down: 0, up: 0 })
            sample.current = null
          }
          if (s.runtime) {
            seenRuntime.current = s.runtime
            if (!applying.current && pendingRuntime.current && s.runtime !== pendingRuntime.current) {
              pendingRuntime.current = undefined
              setPendingChanges([])
            }
          }
          if (runtimeChanged) {
            lastGood.current.clear()
            setProbedAt('')
            setProbedAtMs(0)
          }
          setSetupRequired(Boolean(s.setup_required))
          if (s.setup_required || s.offline) {
            setStatus(null)
            setOnline(false)
            lastGood.current.clear()
            setProbedAt('')
            setProbedAtMs(0)
            setRates({ down: 0, up: 0 })
            sample.current = null
            if (s.offline) setErrors((e) => ({ ...e, status: s.error ?? 'TsuLab 已停止' }))
            else clearError('status')
            break
          }
          setStatus(s)
          const t = performance.now()
          const down = s.stats.bytes_down
          const up = s.stats.bytes_up
          const last = sample.current
          if (!last) {
            sample.current = { t, down, up, runtime: s.runtime }
          } else if (last.runtime !== s.runtime) {
            // 内核重启后保留已有走势，只重置采样基线，避免图表突然清空。
            sample.current = { t, down, up, runtime: s.runtime }
            setRates({ down: 0, up: 0 })
          } else if (down < last.down || up < last.up) {
            // 累计计数回退通常是统计重置或瞬时缺失：先保留原基线观察一拍，
            // 避免写入 0 值并在下一拍把恢复后的累计值算成尖峰。
            const zero = down === 0 && up === 0 && (last.down > 0 || last.up > 0)
            sample.current = last.dropped && !zero
              ? { t, down, up, runtime: s.runtime }
              : { ...last, dropped: true }
          } else if ((t - last.t) / 1000 >= 0.5) {
            // 同一时刻可能有多次 /status 拉取（切页、手动刷新），间隔过短时不采样速率，避免尖峰。
            const dt = (t - last.t) / 1000
            const next = {
              down: (down - last.down) / dt,
              up: (up - last.up) / dt,
            }
            setRates(next)
            setRateHistory((h) => [...h, next].slice(-HISTORY))
            sample.current = { t, down, up, runtime: s.runtime }
          } else if (last.dropped) {
            sample.current = { ...last, dropped: false }
          }
          setLastUpdated(new Date().toLocaleTimeString('zh-CN', { hour12: false }))
          clearError('status')
          setOnline(true)
          break
        }
        case 'connections': {
          const next = await api.readConnections()
          if (generation !== kernelGeneration.current) return
          setConnections((prev) => (sameConnections(prev, next) ? prev : next))
          clearError('connections')
          break
        }
        case 'names': {
          const { enabled, recent } = await api.readNames()
          if (generation !== kernelGeneration.current) return
          if (!sameNames(namesRef.current, recent)) {
            namesRef.current = recent
            setNames(recent)
          }
          setNamesEnabled(enabled)
          const cache = domainCache.current
          const now = Date.now()
          let cleared = false
          const changed = new Set<string>()
          if (enabled === false) {
            if (cache.size) {
              cache.clear()
              cleared = true
            }
          } else {
            for (const { name, addrs } of recent) {
              if (!name) continue
              for (const address of addrs) {
                const key = address.toLowerCase()
                let domains = cache.get(key)
                if (!domains) {
                  domains = new Map()
                  cache.set(key, domains)
                }
                if (!domains.has(name)) changed.add(key)
                domains.set(name, now)
              }
            }
          }
          for (const [address, domains] of cache) {
            let expired = false
            for (const [domain, lastSeen] of domains) {
              if (now - lastSeen > DOMAIN_TTL_MS) {
                domains.delete(domain)
                expired = true
              }
            }
            if (expired || !domains.size) changed.add(address)
            if (!domains.size) cache.delete(address)
          }
          // 只有连接页使用这个展示索引；导流页只消费原始 names 记录。
          if (view.current.includes('domains')) {
            if (domainsStale.current) {
              domainsStale.current = false
              const index = new Map<string, string[]>()
              for (const [address, domains] of cache) index.set(address, [...domains.keys()])
              setDomainsByAddress(index)
            } else if (cleared) {
              setDomainsByAddress((prev) => (prev.size ? new Map() : prev))
            } else if (changed.size) {
              const updates: [string, string[] | null][] = []
              for (const address of changed) {
                const domains = cache.get(address)
                updates.push([address, domains?.size ? [...domains.keys()] : null])
              }
              setDomainsByAddress((prev) => {
                const next = new Map(prev)
                for (const [address, list] of updates) {
                  if (list) next.set(address, list)
                  else next.delete(address)
                }
                return next
              })
            }
          } else if (cleared || changed.size) {
            domainsStale.current = true
          }
          clearError('names')
          break
        }
        case 'events': {
          try {
            const next = await api.readEvents()
            if (generation !== kernelGeneration.current) return
            setEvents((prev) => (sameEvents(prev, next) ? prev : next))
          } catch {
            /* 网关事件读取失败时保留旧结果，不打断页面轮询 */
          }
          break
        }
        case 'logs': {
          const prevNext = logNext.current
          const { lines, next } = await api.readLogs(prevNext)
          if (generation !== kernelGeneration.current) return
          // 内核重启后环形日志编号回退：清空重读，避免 /logs?after=N 永远为空。
          if (next < prevNext) {
            logNext.current = 0
            setLogs([])
            break
          }
          logNext.current = next
          if (lines.length) {
            setLogs((prev) =>
              [...prev, ...lines.map((l) => ({ level: levelOf(l.text), text: redactLog(l.text) }))].slice(-400),
            )
          }
          clearError('logs')
          break
        }
        case 'fields': {
          const revision = savedRevision.current
          const next = await api.readFields()
          if (generation !== kernelGeneration.current) return
          setFields(next)
          if (revision === savedRevision.current) setSavedEdits((edits) => Object.keys(edits).length ? {} : edits)
          clearError('fields')
          break
        }
        case 'provider': {
          const next = await api.readProvider()
          if (generation !== kernelGeneration.current) return
          setProvider(next)
          clearError('provider')
          break
        }
        case 'nodes': {
          const sequence = probeSequence.current
          const list = await api.listNodes()
          if (sequence === probeSequence.current && generation === kernelGeneration.current && !probeInFlight.current) {
            setNodes(prev => {
              const cached = new Map(prev.map(n => [n.name,n]))
              return (list ?? []).map(n => {
                const old = cached.get(n.name)
                return old && old.id === n.id && old.transport === n.transport && n.supported !== false && old.probe ? {...n,ok:old.ok,rtt_ms:old.rtt_ms,probe:old.probe,method:old.method,timeout:old.timeout} : n
              })
            })
          }
          break
        }
        case 'domains':
          break
      }
    } catch {
      if (generation !== kernelGeneration.current) return
      if (k === 'status') {
        setOnline(false)
        lastGood.current.clear()
        setProbedAt('')
        setProbedAtMs(0)
        setSetupRequired(false)
        setRates({ down: 0, up: 0 })
        sample.current = null
      }
      const message = '控制接口不可达或超时'
      setErrors((e) => (e[k] === message ? e : { ...e, [k]: message }))
    }
  }, [clearError, invalidateProbes])

  const fetchKey = useCallback(async (k: Key, fresh = false) => {
    const generation = kernelGeneration.current
    if (kernelChanging.current) return
    if (fresh) await pending.current.get(k)
    if (kernelChanging.current || generation !== kernelGeneration.current) return
    const running = pending.current.get(k)
    if (running) return running
    const request = loadKey(k).finally(() => {
      if (pending.current.get(k) === request) pending.current.delete(k)
    })
    pending.current.set(k, request)
    await request
  }, [loadKey])

  const refresh = useCallback(
    async (keys: Key[], watch = false) => {
      if (watch) view.current = keys
      await Promise.all(keys.map((key) => fetchKey(key, !watch)))
    },
    [fetchKey],
  )

  const duringKernelChange = useCallback(async <T,>(job: () => Promise<T>): Promise<T> => {
    if (kernelChanging.current) throw new Error('内核切换进行中，请稍候')
    kernelChanging.current = true
    kernelGeneration.current++
    pending.current.clear()
    invalidateProbes()
    try {
      return await job()
    } finally {
      // 等实际运行内核确认后再恢复轮询，失败回退也走同一流程。
      await loadKey('status')
      kernelChanging.current = false
      await refresh([...new Set<Key>([...view.current, 'fields', 'provider'])])
    }
  }, [invalidateProbes, loadKey, refresh])

  const runBusy = useCallback(
    async <T,>(job: () => Promise<T>): Promise<T> => {
      if (busyRef.current) throw new Error('操作进行中，请稍候')
      busyRef.current = true
      setBusy(true)
      try {
        return await job()
      } finally {
        busyRef.current = false
        setBusy(false)
      }
    },
    [],
  )

  const reloadConfig = useCallback(async () => {
    const result = await runBusy(api.reloadConfig)
    const keys = [...new Set<Key>([...view.current, 'status', 'fields'])]
    void refresh(keys)
    return !result.warning
  }, [runBusy, refresh])


  const stampProbed = useCallback(() => {
    const now = Date.now()
    setProbedAt(new Date(now).toLocaleTimeString('zh-CN', { hour12: false }))
    setProbedAtMs(now)
  }, [])

  useEffect(() => invalidateProbes, [invalidateProbes])

  const runProbe = useCallback(async (force = false, target?: string): Promise<void> => {
    if (kernelChanging.current) return
    if (probeInFlight.current && !force) return probeInFlight.current
    if (force) {
      invalidateProbes()
      measurements.current.clear()
      lastGood.current.clear()
      setProbedAt('')
      setProbedAtMs(0)
    }
    const sequence = ++probeSequence.current
    const generation = kernelGeneration.current
    const valid = () => sequence === probeSequence.current && generation === kernelGeneration.current
    const run = (async () => {
      try {
        const list = await api.listNodes() ?? []
        if (!valid()) return
        setNodes(prev => {
          const byName = new Map(prev.map(n => [n.name,n]))
          return list.map(n => {
            const old = byName.get(n.name)
            const hit = n.id && measurements.current.get(n.id)
            if (hit && !target && n.supported && Date.now()-hit.time < 300000) return {...hit.node,...n,ok:hit.node.ok,rtt_ms:hit.node.rtt_ms}
            return !force && old && old.id === n.id && old.transport === n.transport && n.supported !== false ? { ...old, ...n, ok:old.ok, rtt_ms:old.rtt_ms } : n
          })
        })
        if (!online || !list.length) return
        if (target) setProbingNode({name:target,round:1,total:1})
        else setNodesProbing(true)
        if (pilotRef.current) {
          const work = list.filter(n => n.supported).map((node,index) => ({node,index})).filter(({node})=> {
            if (target) return node.name===target
            const hit=node.id && measurements.current.get(node.id)
            return !hit || Date.now()-hit.time >= 300000
          })
          let cursor = 0
          let done = 0
          const worker = async () => {
            while(valid() && cursor < work.length) {
              const {node,index} = work[cursor++]
              setNodes(prev => prev.map(n => n.name===node.name && n.id===node.id ? {...n, measuring:true} : n))
              let best: api.NodeInfo | undefined
              let bestRtt = Infinity
              let failure: api.NodeInfo | undefined
              let reason = ''
              for (let round=0; round<3 && valid(); round++) {
                let result: api.NodeInfo
                try {
                  result = await api.probeLab(index, node.id)
                } catch (e) {
                  reason = e instanceof Error ? e.message : '控制接口不可用'
                  break
                }
                if (!valid()) return
                if (result?.name !== node.name) {
                  failure = result
                  reason = result?.reason ?? result?.error ?? '节点已变化'
                  break
                }
                if (!result.ok) {
                  failure = result
                  reason = result.reason ?? result.error ?? (result.timeout ? '探测超时' : '连接失败')
                  break
                }
                const ms = Math.max(1, Math.round(Number(result.rtt_ms ?? 0)))
                if (ms < bestRtt) {
                  bestRtt = ms
                  best = {...result, rtt_ms: ms}
                }
              }
              if (!valid()) return
              let measured: api.NodeInfo
              if (best) {
                measured = finalizeNode({...node, ...best, ok:true, rtt_ms:bestRtt, reason:undefined},lastGood.current)
              } else {
                const base = failure ? {...node, ...failure, ok:false, rtt_ms:null} : {...node, ok:false, rtt_ms:null}
                measured = finalizeNode({...base, reason:reason || base.reason || '探测失败'},lastGood.current)
              }
              if (node.id) {
                if (measured.ok) measurements.current.set(node.id,{time:Date.now(),node:measured})
                else measurements.current.delete(node.id)
              }
              setNodes(prev => prev.map(n => n.name===node.name && n.id===node.id ? measured : n))
              if (!target) setProbeProgress({round:++done,total:work.length})
            }
          }
          await Promise.all(Array.from({length:Math.min(8,work.length)},worker))
          if (valid() && !target && list.some(n=>n.supported)) stampProbed()
        } else {
          const result = await api.probeNodes()
          if (!valid() || !result.probed) return
          const byName = new Map((result.nodes ?? []).map(n=>[n.name,n]))
          const measured = list.map(n => {
            const r = byName.get(n.name)
            return r && n.supported !== false ? finalizeNode({...n,ok:r.ok,rtt_ms:r.ok?r.rtt_ms:null},lastGood.current) : n
          })
          setNodes(measured)
          stampProbed()
        }
      } catch {
        if (valid()) notify('节点读取或探测失败', undefined, 'error')
      } finally {
        if (sequence === probeSequence.current) {
          setNodesProbing(false)
          setProbeProgress(null)
          setProbingNode(null)
          probeInFlight.current=null
        }
      }
    })()
    probeInFlight.current=run
    return run
  }, [online, invalidateProbes, stampProbed])
  const probeNodes = useCallback((force = false) => runProbe(force), [runProbe])
  const probeNode = useCallback((name:string) => runProbe(false,pilotRef.current ? name : undefined), [runProbe])

  const setIntervalSec = useCallback((s: number) => {
    setIntervalSecState(s)
    try {
      sessionStorage.setItem('tsu.interval', String(s))
    } catch {
      /* ignore */
    }
  }, [])

  useEffect(() => {
    let disposed = false
    const track = ({ from, label, error, warning }: api.ApplyNotice) => {
      if (disposed) return
      if (warning) notify('配置已保存，热加载有警告', warning, 'warning')
      if (!from && !error) return
      setPendingChanges((stored) => stored.includes(label) ? stored : [...stored, label])
      pendingRuntime.current = from ?? seenRuntime.current
      if (error) notify('配置已保存，应用未确认', error, 'warning')
      if (!from || applying.current?.from === from) return
      applying.current?.controller.abort()
      const controller = new AbortController()
      applying.current = { from, controller }
      setRestarting(true)
      void api.waitForApply(from, controller.signal).then((result) => {
        if (controller.signal.aborted) return
        applying.current = null
        setRestarting(false)
        if (result.error) {
          notify(result.cancelled ? '已取消内核重启' : '内核未能重新加载', result.error, 'warning')
          return
        }
        pendingRuntime.current = undefined
        setPendingChanges([])
        void refresh([...new Set<Key>([...view.current, 'status', 'fields'])])
        notify('配置已重新加载', undefined, 'success')
      })
    }
    const unsubscribe = api.onApply(track)
    void api.readApply().then((task) => {
      if (task && task.phase !== 'applied') track({ from: task.from, label: '配置' })
    }).catch(() => {})
    return () => {
      disposed = true
      unsubscribe()
      applying.current?.controller.abort()
      applying.current = null
    }
  }, [refresh])

  // 轮询心跳：/status 恒定；日志在列表页持续追加；页面隐藏即暂停
  useEffect(() => {
    const tick = async () => {
      if (document.hidden) return
      const keys = new Set<Key>(['status', ...view.current.filter((key) => key !== 'connections' && key !== 'names' && key !== 'domains')])
      await Promise.all([...keys].map((key) => fetchKey(key)))
    }
    let warmup: ReturnType<typeof setTimeout>
    const sampleSoon = () => {
      clearTimeout(warmup)
      if (document.hidden) {
        sample.current = null
        return
      }
      void tick()
      warmup = setTimeout(() => {
        if (!document.hidden) void fetchKey('status')
      }, 750)
    }
    const timer = setInterval(tick, intervalSec * 1000)
    sampleSoon()
    document.addEventListener('visibilitychange', sampleSoon)
    return () => {
      clearInterval(timer)
      clearTimeout(warmup)
      document.removeEventListener('visibilitychange', sampleSoon)
    }
  }, [intervalSec, fetchKey])

  useEffect(() => {
    const tick = () => {
      if (document.hidden || !view.current.includes('connections')) return
      void fetchKey('connections')
      void fetchKey('names')
    }
    const timer = setInterval(tick, 1000)
    document.addEventListener('visibilitychange', tick)
    return () => {
      clearInterval(timer)
      document.removeEventListener('visibilitychange', tick)
    }
  }, [fetchKey])

  const value = useMemo<Store>(
    () => ({
      status,
      pilot,
      fields,
      provider,
      nodes,
      errors,
      busy,
      online,
      setupRequired,
      intervalSec,
      rates,
      rateHistory,
      lastUpdated,
      gatewayMode,
      pendingChanges,
      restarting,
      restartNeedsAdmin,
      savedEdits,
      acceptSavedEdits,
      nodesProbing,
      nodesProbed,
      probeProgress,
      probingNode,
      probedAt,
      probedAtMs,
      logs,
      dns,
      dnsBusy,
      setDns,
      setDnsBusy,
      refresh,
      reloadConfig,
      gatewayTools,
      localConfig,
      events,
      probeNodes,
      probeNode,
      duringKernelChange,
      runBusy,
      setIntervalSec,
    }),
    [
      status,
      pilot,
      fields,
      provider,
      nodes,
      errors,
      busy,
      online,
      setupRequired,
      intervalSec,
      rates,
      rateHistory,
      lastUpdated,
      gatewayMode,
      pendingChanges,
      restarting,
      restartNeedsAdmin,
      savedEdits,
      acceptSavedEdits,
      nodesProbing,
      nodesProbed,
      probeProgress,
      probingNode,
      probedAt,
      probedAtMs,
      logs,
      dns,
      dnsBusy,
      refresh,
      reloadConfig,
      gatewayTools,
      localConfig,
      events,
      probeNodes,
      probeNode,
      duringKernelChange,
      runBusy,
      setIntervalSec,
    ],
  )

  const feed = useMemo<Feed>(
    () => ({ connections, names, namesEnabled, domainsByAddress }),
    [connections, names, namesEnabled, domainsByAddress],
  )

  const meta = useMemo<StoreMeta>(() => ({ refresh, gatewayMode, gatewayTools, pilot }), [refresh, gatewayMode, gatewayTools, pilot])

  return (
    <MetaCtx.Provider value={meta}>
      <Ctx.Provider value={value}>
        <FeedCtx.Provider value={feed}>{children}</FeedCtx.Provider>
      </Ctx.Provider>
    </MetaCtx.Provider>
  )
}

export function useStore(): Store {
  const s = useContext(Ctx)
  if (!s) throw new Error('StoreProvider missing')
  return s
}

/** 连接与 DNS 原始数据单独订阅：外壳和低频页面不随每秒刷新重渲染。 */
export function useFeed(): Feed {
  const s = useContext(FeedCtx)
  if (!s) throw new Error('StoreProvider missing')
  return s
}

/** 只订阅外壳要用的三项；不要在页面组件里拿它读高频数据。 */
export function useStoreMeta(): StoreMeta {
  const s = useContext(MetaCtx)
  if (!s) throw new Error('StoreProvider missing')
  return s
}

export { api, notify }