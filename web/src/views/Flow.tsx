import { useEffect, useMemo, useRef, useState, type ReactNode } from 'react'
import {
  ArrowRight,
  ArrowUpRight,
  GitBranch,
  Route as RouteIcon,
} from 'lucide-react'
import { Dot, PageHead } from '@/components/chrome'
import { PreviewDialog, Rtt } from '@/components/dialogs'
import { deviceColor, FlowGraph, type FlowPulse } from '@/components/flow-graph'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { Empty, ListCard, ListFoot, ListHead } from '@/components/ui/card'
import { Segmented } from '@/components/ui/segmented'
import { api, useFeed, useStore } from '@/lib/store'
import { groupOrder, sortLanesByGroupOrder } from '@/lib/group-order'
import type { DnsDecision, ServerStatus } from '@/lib/model'
import type { HostDevice } from '@/lib/api'
import type { LocateTarget } from '@/views/Rules'

type Tone = 'ok' | 'warn' | 'err' | 'acc' | 'idle'
type Filter = 'all' | 'proxy' | 'domestic' | 'foreign' | 'direct' | 'block'

interface VerdictMeta {
  label: string
  color: string
  variant: 'green' | 'accent' | 'red' | 'muted' | 'amber'
}

const VERDICT: Record<string, VerdictMeta> = {
  proxy: { label: '代理', color: '#818cf8', variant: 'accent' },
  direct: { label: '直连', color: '#34d399', variant: 'green' },
  domestic: { label: '国内', color: '#2dd4bf', variant: 'green' },
  foreign: { label: '国外', color: '#38bdf8', variant: 'accent' },
  block: { label: '拦截', color: '#d97878', variant: 'red' },
}
const UNKNOWN_VERDICT: VerdictMeta = { label: '未判定', color: '#94a3b8', variant: 'muted' }
const verdictOf = (v: string): VerdictMeta => VERDICT[v] ?? { ...UNKNOWN_VERDICT, label: v || UNKNOWN_VERDICT.label }

const LANE_COLORS = ['#38bdf8', '#2dd4bf', '#fbbf24', '#f472b6', '#a78bfa', '#fb923c', '#34d399', '#22d3ee', '#c084fc', '#a3e635', '#facc15', '#818cf8']
const CATEGORY_COLORS: Record<string, string> = {
  direct: '#34d399',
  domestic: '#2dd4bf',
  foreign: '#38bdf8',
  block: '#d97878',
  proxy: '#818cf8',
}

const ASKED: Record<string, string> = {
  stale: '旧缓存应答',
  domestic: '国内上游解析',
  cached: '缓存命中',
  probe: '探测结果',
}

const FILTERS: { value: Filter; label: string }[] = [
  { value: 'all', label: '全部' },
  { value: 'proxy', label: '代理' },
  { value: 'domestic', label: '国内' },
  { value: 'foreign', label: '国外' },
  { value: 'direct', label: '直连' },
  { value: 'block', label: '拦截' },
]

function groupName(id: string): string {
  if (id === 'direct') return '直连'
  if (id === 'proxy') return '漏网之鱼'
  if (id === 'block' || id === 'reject') return '拦截'
  if (id === 'domestic') return '国内直连'
  if (id === 'non-cn') return '非中国'
  if (id === 'smart') return '智能分流'
  return api.GROUPS.find((g) => g.id === id)?.label ?? api.groupLabel(id)
}

interface ByInfo {
  kind: string
  label: string
  target?: string
  matched?: string
}

/** 把内核 names 记录里的 by 串拆成可读的规则描述。 */
function parseBy(raw: string): ByInfo {
  const text = (raw ?? '').trim()
  if (!text) return { kind: 'other', label: '未记录规则' }
  if (text === 'site') return { kind: 'site', label: '站点分类' }
  if (text === 'probe') return { kind: 'probe', label: '解析探测' }
  const parts = text.split(',').map((s) => s.trim())
  if (parts[0] === 'list' && parts.length >= 2) {
    const url = parts[1]
    const m = parts.slice(2).join(',').match(/^([^\s(]+)\s*(?:\(([^)]+)\))?\s*$/)
    const file = url.split('/').filter(Boolean).pop() ?? url
    const category = file.replace(/\.list$/i, '')
    const kind = url.includes('/geoip/') ? 'GeoIP' : 'GeoSite'
    return { kind: 'list', label: `${kind} · ${category}`, target: m?.[1], matched: m?.[2] }
  }
  if (parts.length >= 3) {
    const value = parts.slice(1, -1).join(',')
    return { kind: parts[0], label: `${parts[0]} · ${value}`, target: parts[parts.length - 1], matched: value }
  }
  return { kind: 'other', label: text }
}

function targetName(d: Pick<DnsDecision, 'lane' | 'verdict'>): string {
  if (d.lane) return groupName(d.lane)
  switch (d.verdict) {
    case 'direct':
      return '直连'
    case 'domestic':
      return '国内直连'
    case 'foreign':
    case 'proxy':
      return '漏网之鱼'
    case 'block':
      return '拦截'
    default:
      return d.verdict || '未判定'
  }
}

function timeOf(at?: string): string {
  if (!at) return '—'
  const d = new Date(at)
  return Number.isNaN(d.getTime()) ? '—' : d.toLocaleTimeString('zh-CN', { hour12: false })
}

const fmtNum = (n: number) => n.toLocaleString('en-US')
const shortNum = (n: number) => (n >= 10000 ? `${(n / 1000).toFixed(1)}k` : fmtNum(n))

function tint(hex: string, alpha: number): string {
  const n = parseInt(hex.replace('#', ''), 16)
  return `rgba(${(n >> 16) & 255}, ${(n >> 8) & 255}, ${n & 255}, ${alpha})`
}

interface DistItem {
  key: string
  label: string
  sub: string
  color: string
  queries: number
  decisions: number
  share: number
  lastTs: number
}

/** 链路图只展示最近 30 分钟内真正命中过的去向，长时间未命中的规则隐藏。 */
const ACTIVE_WINDOW_MS = 30 * 60_000

interface Rect {
  x: number
  y: number
  w: number
  h: number
}

/** 二分切分矩形（按权重就近对半分，长边方向切），百分比坐标系。 */
function layoutTreemap<T extends { value: number }>(items: T[], w = 100, h = 100): { item: T; rect: Rect }[] {
  if (!items.length) return []
  if (items.length === 1) return [{ item: items[0], rect: { x: 0, y: 0, w, h } }]
  const total = items.reduce((a, b) => a + b.value, 0) || 1
  let acc = 0
  let split = 1
  let best = Infinity
  for (let i = 1; i < items.length; i++) {
    acc += items[i - 1].value
    const diff = Math.abs(acc - total / 2)
    if (diff < best) {
      best = diff
      split = i
    }
  }
  const left = items.slice(0, split)
  const right = items.slice(split)
  const frac = left.reduce((a, b) => a + b.value, 0) / total
  if (w >= h) {
    return [
      ...layoutTreemap(left, w * frac, h),
      ...layoutTreemap(right, w * (1 - frac), h).map((r) => ({ ...r, rect: { ...r.rect, x: r.rect.x + w * frac } })),
    ]
  }
  return [
    ...layoutTreemap(left, w, h * frac),
    ...layoutTreemap(right, w, h * (1 - frac)).map((r) => ({ ...r, rect: { ...r.rect, y: r.rect.y + h * frac } })),
  ]
}

function Chip({ children }: { children: ReactNode }) {
  return (
    <span className="inline-flex h-[19px] max-w-full items-center truncate rounded-[4px] bg-secondary px-1.5 align-middle font-mono text-[11px] leading-none text-fg-2">
      {children}
    </span>
  )
}

function Metric({ value, label }: { value: string; label: string }) {
  return (
    <div className="min-w-0">
      <div className="font-mono text-[19px] font-semibold leading-6 tracking-[-.02em] tabular-nums text-foreground">{value}</div>
      <div className="mt-0.5 whitespace-nowrap text-[11px] text-muted-foreground">{label}</div>
    </div>
  )
}

/** 按 IPv4 数值顺序排设备（192.168.1.2 在 192.168.1.10 前）。 */
function ipRank(ip: string): number {
  const parts = ip.split('.').map(Number)
  return parts.length === 4 && parts.every((n) => Number.isFinite(n))
    ? ((parts[0] * 256 + parts[1]) * 256 + parts[2]) * 256 + parts[3]
    : Number.MAX_SAFE_INTEGER
}

/** 旁路由网关事件里的 `LAN <mac> <old> -> <ip>` 记录，用作 /api/devices 不可用时的兜底。 */
function devicesFromEvents(events: { text: string }[]): HostDevice[] {
  const byMac = new Map<string, HostDevice>()
  for (const ev of [...events].reverse()) {
    const m = /^LAN\s+(\S+)\s+(?:\S+\s+)?->\s*(\S+)/.exec(ev.text)
    if (!m) continue
    const ip = m[2]
    if (!/^\d+\.\d+\.\d+\.\d+$/.test(ip)) continue
    byMac.set(m[1], { ip, mac: m[1] })
  }
  return [...byMac.values()].sort((a, b) => ipRank(a.ip) - ipRank(b.ip))
}

export function Flow({ onLocateRule }: { onLocateRule: (target?: LocateTarget) => void }) {
  const { status, fields, online, gatewayTools, events } = useStore()
  const { connections, names } = useFeed()
  const [filter, setFilter] = useState<Filter>('all')
  const [limit, setLimit] = useState(60)
  const [previewAddr, setPreviewAddr] = useState<string | null>(null)
  const [hostDevices, setHostDevices] = useState<HostDevice[] | null>(null)
  const [pulses, setPulses] = useState<FlowPulse[]>([])
  const latestTsRef = useRef<number | null>(null)
  const rrRef = useRef(0)
  const pulseSeq = useRef(0)
  const pulseTimers = useRef<number[]>([])

  const lanes = useMemo(() => sortLanesByGroupOrder(status?.lanes ?? [], fields), [status?.lanes, fields])
  const laneMap = useMemo(() => new Map(lanes.map((l) => [l.name, l])), [lanes])
  const apps = useMemo(() => new Set(connections.map((c) => c.app).filter(Boolean)).size, [connections])

  // 旁路由全屋透明代理：网关主机（gatewayTools）或配置了局域网网段。
  const wholeHome = gatewayTools || (Boolean(fields?.gateway_enabled) && (fields?.gateway_lan?.length ?? 0) > 0)

  // /api/devices 由网关主机从 /run/tsu/devices 提供；旧版内核没有该接口时退回解析网关事件里的 LAN 记录。
  useEffect(() => {
    if (!wholeHome) return
    let alive = true
    const load = () => {
      api
        .readDevices()
        .then((list) => {
          if (alive) setHostDevices(list)
        })
        .catch(() => {
          if (alive) setHostDevices([])
        })
    }
    load()
    const timer = window.setInterval(() => {
      if (!document.hidden) load()
    }, 15_000)
    return () => {
      alive = false
      window.clearInterval(timer)
    }
  }, [wholeHome, status?.runtime])

  const eventDevices = useMemo(() => (wholeHome ? devicesFromEvents(events) : []), [wholeHome, events])
  const deviceList = useMemo(() => {
    const list = hostDevices?.length ? hostDevices : eventDevices
    return [...list].filter((d) => d.ip).sort((a, b) => ipRank(a.ip) - ipRank(b.ip))
  }, [hostDevices, eventDevices])

  const dist = useMemo(() => {
    const rank = fields ? groupOrder(fields) : []
    const laneColor = new Map(rank.map((id, i) => [id, LANE_COLORS[i % LANE_COLORS.length]]))
    const map = new Map<string, DistItem>()
    for (const d of names) {
      const key = d.lane ? `lane:${d.lane}` : `verdict:${d.verdict || 'unknown'}`
      let item = map.get(key)
      if (!item) {
        const v = verdictOf(d.verdict)
        const color = d.lane
          ? (laneColor.get(d.lane) ?? LANE_COLORS[map.size % LANE_COLORS.length])
          : (CATEGORY_COLORS[d.verdict] ?? v.color)
        item = {
          key,
          label: targetName(d),
          sub: d.lane ? d.lane : (d.verdict || 'unknown'),
          color,
          queries: 0,
          decisions: 0,
          share: 0,
          lastTs: 0,
        }
        map.set(key, item)
      }
      item.queries += Math.max(1, d.count ?? 1)
      item.decisions += 1
      const ts = d.at ? Date.parse(d.at) : NaN
      if (Number.isFinite(ts) && ts > item.lastTs) item.lastTs = ts
    }
    const items = [...map.values()].sort((a, b) => b.queries - a.queries)
    const total = items.reduce((a, b) => a + b.queries, 0) || 1
    return { items: items.map((it) => ({ ...it, share: (it.queries / total) * 100 })), total }
  }, [names, fields])

  const tiles = useMemo(() => {
    const main: DistItem[] = []
    const rest: DistItem[] = []
    dist.items.forEach((it, i) => {
      if (i < 5 && it.share >= 4) main.push(it)
      else rest.push(it)
    })
    if (rest.length === 1) {
      main.push(rest[0])
    } else if (rest.length > 1) {
      const queries = rest.reduce((a, b) => a + b.queries, 0)
      const decisions = rest.reduce((a, b) => a + b.decisions, 0)
      const share = rest.reduce((a, b) => a + b.share, 0)
      main.push({
        key: 'treemap:other',
        label: `其他 ${rest.length} 项`,
        sub: '较小去向',
        color: '#94a3b8',
        queries,
        decisions,
        share,
        lastTs: Math.max(...rest.map((r) => r.lastTs)),
      })
    }
    return layoutTreemap(main.map((it) => ({ ...it, value: it.queries })))
  }, [dist.items])

  const exits = useMemo(() => {
    if (status?.servers?.length) {
      return [...status.servers].sort((a, b) => b.connections - a.connections || a.name.localeCompare(b.name))
    }
    const map = new Map<string, ServerStatus>()
    for (const lane of lanes) {
      const name = lane.exit || lane.on
      const cur = map.get(name) ?? { name, connections: 0, in_use: false, lanes: [], rtt_ms: lane.rtt_ms }
      cur.connections += lane.connections
      cur.in_use ||= lane.connections > 0
      cur.lanes.push(lane.name)
      map.set(name, cur)
    }
    return [...map.values()].sort((a, b) => b.connections - a.connections)
  }, [status, lanes])

  const ns = status?.names
  const sumProxy = dist.items
    .filter((i) => i.key === 'verdict:proxy' || i.key.startsWith('lane:'))
    .reduce((a, b) => a + b.queries, 0)
  const sumDirect = dist.items
    .filter((i) => i.key === 'verdict:direct' || i.key === 'verdict:domestic')
    .reduce((a, b) => a + b.queries, 0)
  const sumBlocked = dist.items.filter((i) => i.key === 'verdict:block').reduce((a, b) => a + b.queries, 0)
  const statQuestions = ns?.questions ?? dist.total
  const statProxy = ns?.proxy ?? sumProxy
  const statDirect = ns ? (ns.direct ?? 0) + (ns.domestic ?? 0) : sumDirect
  const statBlocked = ns?.blocked ?? sumBlocked
  const proxyPct = statQuestions ? Math.min(100, Math.round((statProxy / statQuestions) * 100)) : 0

  const latest = names[0]
  const latestBy = latest ? parseBy(latest.by) : null

  // 右侧「实时分流去向」：最近决策里出现过的每个分流组与去向，按查询量排序。
  const targets = useMemo(
    () =>
      dist.items.map((it) => {
        let sub: string
        if (it.key.startsWith('lane:')) {
          const id = it.key.slice(5)
          const lane = laneMap.get(id)
          const exit = lane?.exit ?? fields?.lanes[id] ?? '—'
          const state = lane ? (lane.starting ? ' · 握手中' : lane.closed ? ' · 不可用' : '') : ''
          sub = `出口 ${exit}${state}`
        } else {
          const verdict = it.key.slice(8)
          if (verdict === 'block') sub = '已拦截'
          else if (verdict === 'direct' || verdict === 'domestic') sub = '直连'
          else sub = `默认出口 ${status?.active ?? '—'}`
        }
        return { key: it.key, label: it.label, color: it.color, queries: it.queries, sub, lastTs: it.lastTs }
      }),
    [dist.items, laneMap, fields, status?.active],
  )

  // 链路图只保留有命中且最近仍在命中的去向；没有命中的规则不画节点和连线。
  const activeCutoff = Date.now() - ACTIVE_WINDOW_MS
  const activeTargets = targets
    .filter((t) => t.queries > 0 && t.lastTs >= activeCutoff)
    .map((t) => ({ key: t.key, label: t.label, color: t.color, queries: t.queries, sub: t.sub }))
  const idleHint = dist.items.length > 0 && targets.length > 0 ? '最近 30 分钟暂无规则命中' : undefined
  const activeSig = activeTargets.map((t) => t.key).join('|')

  // 监听新到达的 DNS 决策：每次新命中生成一次请求光点（设备 → 网关 → 命中的规则）。
  // 内核若带了 client/mac 字段就按设备归属；没有时在局域网设备间轮流分配颜色。
  useEffect(() => {
    if (!names.length) return
    let maxTs = 0
    for (const d of names) {
      const ts = d.at ? Date.parse(d.at) : NaN
      if (Number.isFinite(ts) && ts > maxTs) maxTs = ts
    }
    if (!maxTs) return
    const prev = latestTsRef.current
    latestTsRef.current = maxTs
    const allowed = new Set(activeSig ? activeSig.split('|') : [])
    if (!allowed.size) return
    const source =
      prev === null
        ? names.slice(0, 1)
        : names.filter((d) => {
            const ts = d.at ? Date.parse(d.at) : NaN
            return Number.isFinite(ts) && ts > prev
          })
    if (!source.length) return
    const seen = new Set<string>()
    const made: FlowPulse[] = []
    for (const d of source) {
      const key = d.lane ? `lane:${d.lane}` : `verdict:${d.verdict || 'unknown'}`
      if (seen.has(key) || !allowed.has(key)) continue
      let deviceId: string
      let color: string
      if (!wholeHome) {
        deviceId = 'local'
        color = deviceColor(0)
      } else if (deviceList.length) {
        const client = (d.client ?? '').toLowerCase()
        const mac = (d.mac ?? '').toLowerCase()
        let idx =
          client || mac
            ? deviceList.findIndex(
                (x) => (mac && x.mac?.toLowerCase() === mac) || (client && x.ip.toLowerCase() === client),
              )
            : -1
        if (idx < 0) {
          idx = rrRef.current % deviceList.length
          rrRef.current += 1
        }
        const dev = deviceList[idx]
        deviceId = dev.mac || dev.ip
        color = deviceColor(idx)
      } else {
        break
      }
      seen.add(key)
      made.push({ id: `${Date.now()}-${pulseSeq.current++}`, targetKey: key, deviceId, color })
      if (made.length >= 3) break
    }
    if (!made.length) return
    setPulses((list) => [...list, ...made].slice(-8))
    const ids = new Set(made.map((p) => p.id))
    const timer = window.setTimeout(() => {
      setPulses((list) => list.filter((p) => !ids.has(p.id)))
    }, 1800)
    pulseTimers.current.push(timer)
    if (pulseTimers.current.length > 24) {
      pulseTimers.current
        .splice(0, pulseTimers.current.length - 24)
        .forEach((t) => window.clearTimeout(t))
    }
  }, [names, wholeHome, deviceList, activeSig])

  useEffect(
    () => () => {
      pulseTimers.current.forEach((t) => window.clearTimeout(t))
    },
    [],
  )

  const modeLabel = !fields ? '读取中…' : !fields.gateway_enabled ? '本机代理' : fields.china_direct ? '规则分流 · 国内直连' : '全局代理'

  const counts = useMemo(() => {
    const c: Record<Filter, number> = { all: names.length, proxy: 0, domestic: 0, foreign: 0, direct: 0, block: 0 }
    for (const d of names) {
      if (d.verdict in c && d.verdict !== 'all') c[d.verdict as Filter] += 1
    }
    return c
  }, [names])

  const filterOptions: { value: Filter; label: string }[] = FILTERS.map((f) => ({
    value: f.value,
    label: `${f.label}${counts[f.value] ? ` ${counts[f.value]}` : ''}`,
  }))

  const filtered = useMemo(() => (filter === 'all' ? names : names.filter((d) => d.verdict === filter)), [names, filter])
  const visible = filtered.slice(0, limit)

  const latestLane = latest?.lane ? laneMap.get(latest.lane) : undefined
  const latestExit = latest?.lane ? (latestLane?.exit ?? fields?.lanes[latest.lane] ?? '—') : ''
  const latestLaneTone: Tone = latestLane ? (latestLane.starting ? 'warn' : latestLane.closed ? 'err' : 'ok') : 'idle'
  const latestVerdict = latest ? verdictOf(latest.verdict) : UNKNOWN_VERDICT

  return (
    <div className="animate-page-in mx-auto flex w-full max-w-[1160px] flex-col gap-3">
      <PageHead
        hint="实时导流 · 网关正在做的分流决定"
        actions={
          <>
            <Button variant="outline" size="sm" onClick={() => setPreviewAddr('')}>
              <RouteIcon className="size-3.5" /> 分流预览
            </Button>
            <Button variant="outline" size="sm" onClick={() => onLocateRule({})}>
              <GitBranch className="size-3.5" /> 规则管理
            </Button>
          </>
        }
      />

      <ListCard>
        <ListHead>
          实时导流
          <span className="text-[11.5px] font-normal text-muted-foreground">
            {lanes.length ? `${lanes.length} 个分流组 · ${exits.length} 个出口节点` : '网关正在做的分流决定'}
          </span>
          <span className="ml-auto inline-flex items-center gap-1.5 text-[11.5px] font-normal text-muted-foreground">
            <Dot tone={online ? 'ok' : 'err'} className={online ? undefined : 'animate-pulse-dot'} />
            {online ? '实时' : '离线'} · 每秒刷新
          </span>
        </ListHead>

        <FlowGraph
          wholeHome={wholeHome}
          devices={deviceList}
          localTun={fields?.tun_addr || '—'}
          online={online}
          modeLabel={modeLabel}
          host={location.host || '127.0.0.1:8787'}
          version={status?.version}
          targets={activeTargets}
          idleHint={idleHint}
          pulses={pulses}
          meta={wholeHome && fields?.gateway_lan?.length ? `LAN ${fields.gateway_lan.join(', ')}` : `${apps} 个应用 · ${connections.length} 连接`}
          lanText={fields?.gateway_lan?.length ? `LAN ${fields.gateway_lan.join(', ')}` : undefined}
          activeExit={status?.active}
          fmt={shortNum}
        />

        <div className="flex flex-wrap items-end justify-between gap-x-6 gap-y-3 border-t border-line-2 px-4 py-3.5 sm:px-5">
          <div className="min-w-0 flex-1 basis-[280px]">
            <div className="text-[12.5px] font-medium text-fg-2">
              {lanes.length} 个分流组 · {lanes.filter((l) => !l.closed && !l.starting).length} 个运行中 · 默认出口 {status?.active ?? '—'}
            </div>
            <p className="mt-1 max-w-[560px] text-[11.5px] leading-relaxed text-muted-foreground">
              应用流量经 TSUI 网关按规则匹配分流组，再交给分组当前出口节点；DNS 决策来自内核 names 记录，出口与延迟来自实时 status。
            </p>
          </div>
          <div className="grid flex-none grid-cols-4 gap-x-7 gap-y-2 max-sm:grid-cols-2">
            <Metric value={status ? fmtNum(statQuestions) : '—'} label="查询总数" />
            <Metric value={status ? fmtNum(statProxy) : '—'} label="代理分流" />
            <Metric value={status ? fmtNum(statDirect) : '—'} label="直连" />
            <Metric value={status ? fmtNum(statBlocked) : '—'} label="拦截" />
          </div>
        </div>
      </ListCard>

      <ListCard>
        <ListHead>
          最近一次导流决策
          {latest && <span className="font-mono text-[11px] font-normal text-muted-foreground">{timeOf(latest.at)}</span>}
          <span className="ml-auto flex items-center gap-1.5 font-normal">
            {latest && (
              <Button variant="secondary" size="sm" onClick={() => setPreviewAddr(latest.name)}>
                <RouteIcon className="size-3.5" /> 分流预览
              </Button>
            )}
            {latest?.lane && (
              <Button variant="secondary" size="sm" onClick={() => onLocateRule({ group: latest.lane, address: latest.name })}>
                <GitBranch className="size-3.5" /> 定位到规则
              </Button>
            )}
          </span>
        </ListHead>

        {latest && latestBy ? (
          <div className="px-4 py-3.5 sm:px-5">
            <ul className="flex flex-col gap-2 text-[12.5px] leading-relaxed">
              <li className="flex items-start gap-2">
                <span className="mt-[7px] flex-none"><Dot tone="acc" /></span>
                <span className="min-w-0 flex-1 text-fg-2">
                  DNS 查询 <b className="font-mono font-medium text-foreground">{latest.name}</b>
                  <span className="text-faint"> · </span>
                  {latest.type || 'A'} 记录
                  {latest.asked && (
                    <>
                      <span className="text-faint"> · </span>
                      {ASKED[latest.asked] ?? latest.asked}
                    </>
                  )}
                  {(latest.count ?? 0) > 1 && (
                    <>
                      <span className="text-faint"> · </span>同名累计 {latest.count} 次
                    </>
                  )}
                </span>
              </li>

              <li className="flex items-start gap-2">
                <span className="mt-[7px] flex-none"><Dot tone="acc" /></span>
                <span className="min-w-0 flex-1 text-fg-2">
                  命中规则 <Chip>{latestBy.label}</Chip>
                  {latestBy.matched && (
                    <>
                      <span className="text-faint"> · </span>匹配{' '}
                      <span className="font-mono text-[11.5px] text-muted-foreground">{latestBy.matched}</span>
                    </>
                  )}
                  <span className="text-faint"> → </span>分流目标 <Chip>{targetName(latest)}</Chip>
                  {!latest.lane && (latest.verdict === 'foreign' || latest.verdict === 'proxy') && (
                    <span className="text-muted-foreground"> · 默认出口 {status?.active ?? '—'}</span>
                  )}
                </span>
              </li>

              {latest.lane ? (
                <li className="flex items-start gap-2">
                  <span className="mt-[7px] flex-none"><Dot tone={latestLaneTone} /></span>
                  <span className="min-w-0 flex-1 text-fg-2">
                    分流组 <Chip>{groupName(latest.lane)}</Chip>
                    <span className="text-faint"> · </span>
                    {latest.lane}
                    <span className="text-faint"> · </span>出口 <span className="font-medium text-foreground">{latestExit}</span>
                    <span className="text-faint"> · </span>
                    {latestLane ? (latestLane.starting ? '握手中' : latestLane.closed ? '不可用' : '在线') : '未运行'}
                    {latestLane?.rtt_ms != null && (
                      <>
                        <span className="text-faint"> · </span>握手 <span className="font-mono">{latestLane.rtt_ms}</span> ms
                      </>
                    )}
                    {latestLane && latestLane.connections > 0 && (
                      <>
                        <span className="text-faint"> · </span>当前 {latestLane.connections} 连接
                      </>
                    )}
                  </span>
                </li>
              ) : (
                <li className="flex items-start gap-2">
                  <span className="mt-[7px] flex-none"><Dot tone={latestVerdict.variant === 'red' ? 'err' : latestVerdict.variant === 'green' ? 'ok' : 'acc'} /></span>
                  <span className="min-w-0 flex-1 text-fg-2">
                    {latest.verdict === 'block'
                      ? '已拦截，不发起连接'
                      : latest.verdict === 'direct'
                        ? '直连，不经过代理'
                        : latest.verdict === 'domestic'
                          ? '国内域名，使用过滤上游解析并直连'
                          : `由默认出口 ${status?.active ?? '—'} 处理（漏网之鱼）`}
                  </span>
                </li>
              )}

              {(latest.addrs?.length ?? 0) > 0 && (
                <li className="flex items-start gap-2">
                  <span className="mt-[7px] flex-none"><Dot tone="ok" /></span>
                  <span className="flex min-w-0 flex-1 flex-wrap items-center gap-1.5 text-fg-2">
                    <span>解析结果</span>
                    {latest.addrs.slice(0, 4).map((a) => (
                      <Chip key={a}>{a}</Chip>
                    ))}
                    {latest.addrs.length > 4 && (
                      <span className="text-[11.5px] text-muted-foreground">+{latest.addrs.length - 4} 个地址</span>
                    )}
                  </span>
                </li>
              )}
            </ul>
          </div>
        ) : (
          <Empty
            title={online ? '暂无导流决策' : '等待内核在线'}
            detail={online ? '收到域名查询后，这里会逐步显示规则命中与出口走向' : '内核恢复后自动刷新'}
          />
        )}
      </ListCard>

      <ListCard>
        <ListHead>
          分流分布
          <span className="text-[11.5px] font-normal text-muted-foreground">按最近 {names.length} 条 DNS 决策 · 面积与查询次数成正比</span>
          <span className="ml-auto text-[11.5px] font-normal text-muted-foreground">共 {fmtNum(dist.total)} 次</span>
        </ListHead>

        {dist.items.length === 0 ? (
          <Empty title="暂无分布数据" detail="收到 DNS 决策记录后，这里按分流去向显示占比" />
        ) : (
          <>
            <div className="flex flex-wrap items-start justify-between gap-4 px-4 pt-3.5 sm:px-5">
              <div className="min-w-0">
                <div className="flex items-center gap-1.5 text-[11.5px] text-muted-foreground">
                  已记录决策
                  <Badge plain variant="green">实时</Badge>
                </div>
                <div className="mt-1 flex items-baseline gap-1.5">
                  <span className="font-mono text-[22px] font-semibold leading-7 tracking-[-.02em]">{fmtNum(names.length)}</span>
                  <span className="text-[11.5px] text-muted-foreground">条记录 · {fmtNum(dist.total)} 次查询</span>
                </div>
                <div className="mt-0.5 text-[11.5px] text-muted-foreground">来自内核 names 最近决策，分布在 {dist.items.length} 个分流去向</div>
              </div>
              <div className="w-full max-w-[280px]">
                <div className="flex items-baseline justify-between text-[11.5px]">
                  <span className="text-muted-foreground">代理分流占比</span>
                  <span className="font-mono font-medium text-fg-2">{proxyPct}%</span>
                </div>
                <div className="mt-1.5 h-1.5 overflow-hidden rounded-full bg-seg">
                  <div className="h-full rounded-full bg-primary transition-[width] duration-300" style={{ width: `${proxyPct}%` }} />
                </div>
                <div className="mt-1 text-[11px] text-muted-foreground">
                  代理 {fmtNum(statProxy)} 次 · 直连/国内 {fmtNum(statDirect)} 次 · 拦截 {fmtNum(statBlocked)} 次
                </div>
              </div>
            </div>

            <div className="px-4 pt-4 sm:px-5">
              <div className="h-[224px] w-full overflow-hidden rounded-xl border border-line-2 bg-card-2 p-1 max-sm:h-[248px]">
                <div className="relative h-full w-full">
                  {tiles.map(({ item, rect }) => {
                    const compact = rect.w < 8 || rect.h < 9
                    return (
                      <div
                        key={item.key}
                        className="absolute p-[3px]"
                        style={{ left: `${rect.x}%`, top: `${rect.y}%`, width: `${rect.w}%`, height: `${rect.h}%` }}
                        title={`${item.label} · ${item.queries} 次查询 / ${item.decisions} 条决策`}
                      >
                        <div
                          className="flex h-full w-full flex-col overflow-hidden rounded-[9px] px-3 py-2"
                          style={{ background: tint(item.color, 0.14), boxShadow: `inset 0 0 0 1px ${tint(item.color, 0.32)}` }}
                        >
                          {compact ? (
                            <span className="m-auto size-1.5 flex-none rounded-full" style={{ background: item.color }} />
                          ) : (
                            <>
                              <div className="flex min-w-0 items-center gap-1.5">
                                <span className="size-1.5 flex-none rounded-full" style={{ background: item.color }} />
                                <span className="truncate text-[12px] font-semibold leading-4 text-foreground">{item.label}</span>
                              </div>
                              <div className="mt-auto truncate font-mono text-[11px] leading-4 text-muted-foreground">
                                {shortNum(item.queries)} 次 · {item.share < 1 ? '<1' : Math.round(item.share)}%
                              </div>
                            </>
                          )}
                        </div>
                      </div>
                    )
                  })}
                </div>
              </div>
            </div>

            <div className="mt-4 border-t border-line-2">
              {dist.items.map((it) => (
                <div
                  key={it.key}
                  className="flex min-h-[32px] items-center gap-2.5 border-line-2 px-4 text-[12px] not-first:border-t sm:px-5"
                >
                  <span className="size-2 flex-none rounded-[3px]" style={{ background: it.color }} />
                  <span className="w-[92px] flex-none truncate font-medium sm:w-[110px]">{it.label}</span>
                  <span className="hidden w-[76px] flex-none truncate font-mono text-[10.5px] text-muted-foreground sm:block">{it.sub}</span>
                  <span className="ml-auto flex max-w-[280px] flex-1 items-center justify-end gap-2">
                    <span className="hidden h-1.5 max-w-[140px] flex-1 overflow-hidden rounded-full bg-seg sm:block">
                      <span
                        className="block h-full rounded-full"
                        style={{ width: `${Math.max(2, it.share)}%`, background: it.color }}
                      />
                    </span>
                    <span className="w-[64px] flex-none text-right font-mono text-[11px] tabular-nums text-muted-foreground">
                      {shortNum(it.queries)} 次
                    </span>
                    <span className="hidden w-[46px] flex-none text-right font-mono text-[10.5px] tabular-nums text-faint md:block">
                      {it.decisions} 条
                    </span>
                  </span>
                </div>
              ))}
            </div>

            <ListFoot>
              <span>决策权重按同名查询次数累计；代理分流按命中的分流组拆分，未命中分组时归入默认出口。</span>
            </ListFoot>
          </>
        )}
      </ListCard>

      <ListCard>
        <ListHead>
          出口节点
          <span className="text-[11.5px] font-normal text-muted-foreground">{exits.length} 个节点 · {lanes.length} 个分流组</span>
          <span className="ml-auto text-[11.5px] font-normal text-muted-foreground">运行中 {exits.filter((s) => s.in_use).length} 个</span>
        </ListHead>
        {exits.length === 0 ? (
          <Empty title="暂无出口节点" detail={online ? '内核尚未报告出口节点' : '等待内核在线'} />
        ) : (
          exits.map((s) => (
            <div
              key={s.name}
              className="flex flex-wrap items-center gap-x-2.5 gap-y-1.5 border-line-2 px-4 py-2.5 not-first:border-t sm:px-5"
            >
              <Dot tone={s.in_use ? 'ok' : 'idle'} />
              <span className="min-w-0 max-w-[260px] truncate font-medium" title={s.name}>{s.name}</span>
              <Rtt ms={s.rtt_ms} />
              <span className="flex min-w-0 flex-1 flex-wrap items-center gap-1">
                {s.lanes.map((id) => (
                  <Badge key={id} plain className="bg-secondary font-mono text-[10.5px] text-fg-2" title={groupName(id)}>
                    {groupName(id)}
                  </Badge>
                ))}
              </span>
              <span className="ml-auto flex flex-none items-center gap-3 font-mono text-[11.5px] tabular-nums text-muted-foreground">
                <span>{s.lanes.length} 组</span>
                <span>{s.connections} 连接</span>
              </span>
            </div>
          ))
        )}
        <ListFoot>
          <span>来自内核 status.servers：每个节点服务的分流组、当前连接数与握手 RTT。</span>
        </ListFoot>
      </ListCard>

      <ListCard>
        <ListHead>
          导流决策
          <span className="text-[11.5px] font-normal text-muted-foreground">最近 {names.length} 条 · 每秒刷新</span>
          <span className="ml-auto hidden text-[11px] font-normal text-muted-foreground sm:inline">点任意一行打开完整分流预览</span>
        </ListHead>

        <div className="flex flex-wrap items-center gap-2 border-b border-line-2 px-3.5 py-2">
          <Segmented
            size="sm"
            ariaLabel="按分流结果筛选"
            value={filter}
            options={filterOptions}
            onChange={(v) => {
              setFilter(v)
              setLimit(60)
            }}
          />
          <span className="ml-auto text-[11.5px] text-muted-foreground">
            显示 {Math.min(limit, filtered.length)} / {filtered.length} 条
          </span>
        </div>

        {visible.length === 0 ? (
          <Empty
            title={names.length ? '该筛选下暂无决策' : online ? '暂无导流决策' : '等待内核在线'}
            detail={
              names.length
                ? '切换其他筛选条件查看'
                : online
                  ? '内核收到域名查询后会在这里列出规则命中与去向'
                  : '内核恢复后自动刷新'
            }
          />
        ) : (
          visible.map((d, i) => {
            const v = verdictOf(d.verdict)
            const by = parseBy(d.by)
            const lane = d.lane ? laneMap.get(d.lane) : undefined
            const exit = d.lane ? (lane?.exit ?? fields?.lanes[d.lane] ?? '—') : ''
            return (
              <button
                key={`${d.name}-${d.at ?? i}-${i}`}
                type="button"
                onClick={() => setPreviewAddr(d.name)}
                title={`${d.name} · 点击查看分流预览`}
                className="flex w-full items-center gap-2.5 border-line-2 px-3.5 py-2 text-left transition-colors not-first:border-t hover:bg-card-2 focus-visible:bg-card-2 focus-visible:outline-none sm:px-4"
              >
                <span className="w-[58px] flex-none font-mono text-[11px] tabular-nums text-muted-foreground">{timeOf(d.at)}</span>
                <span className="size-1.5 flex-none rounded-full" style={{ background: v.color }} />
                <span className="flex min-w-0 flex-1 flex-col">
                  <span className="flex min-w-0 items-center gap-1.5">
                    <span className="truncate text-[12.5px] font-medium leading-5 text-foreground">{d.name}</span>
                    <span className="flex-none font-mono text-[10.5px] text-faint">{d.type || 'A'}</span>
                    {(d.count ?? 0) > 1 && <span className="flex-none font-mono text-[10.5px] text-faint">×{d.count}</span>}
                  </span>
                  <span className="flex min-w-0 items-center gap-1 truncate text-[11.5px] leading-4 text-muted-foreground">
                    <span className="truncate">
                      {by.label}
                      {by.matched && by.matched !== d.name ? ` · ${by.matched}` : ''}
                    </span>
                    {d.site && (
                      <>
                        <span className="text-faint">·</span>
                        <span className="truncate">{d.site}</span>
                      </>
                    )}
                  </span>
                </span>
                <span className="hidden flex-none items-center gap-1.5 md:flex">
                  {d.lane ? (
                    <>
                      <Badge plain className="bg-primary-soft font-mono text-[10.5px] text-primary">{groupName(d.lane)}</Badge>
                      <ArrowRight size={11} className="text-faint" />
                      <span className="max-w-[150px] truncate font-mono text-[11px] text-fg-2" title={exit}>{exit}</span>
                    </>
                  ) : (
                    <span className="max-w-[170px] truncate text-[11.5px] text-muted-foreground">{targetName(d)}</span>
                  )}
                </span>
                <Badge plain variant={v.variant} className="min-w-[42px] flex-none justify-center">{v.label}</Badge>
                <ArrowUpRight size={13} className="flex-none text-faint" />
              </button>
            )
          })
        )}

        <ListFoot>
          {filtered.length > limit ? (
            <Button variant="secondary" size="sm" onClick={() => setLimit((n) => n + 60)}>
              显示更多（剩余 {filtered.length - limit} 条）
            </Button>
          ) : (
            <span>已显示全部 {filtered.length} 条</span>
          )}
          <span className="ml-auto font-mono text-[11px]">DNS 决策 · 权重 {fmtNum(dist.total)} 次查询</span>
        </ListFoot>
      </ListCard>

      <PreviewDialog
        open={previewAddr !== null}
        onOpenChange={(v) => {
          if (!v) setPreviewAddr(null)
        }}
        initial={previewAddr ?? ''}
        onLocate={(t) => {
          setPreviewAddr(null)
          onLocateRule(t)
        }}
      />
    </div>
  )
}