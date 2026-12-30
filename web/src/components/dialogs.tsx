import { useEffect, useMemo, useRef, useState, type ReactNode } from 'react'
import { ArrowDown, ArrowUp, ArrowUpDown, Check, Copy, LocateFixed, RefreshCw, Route as RouteIcon, Search, X } from 'lucide-react'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import {
  Dialog,
  DialogBody,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog'
import { Input } from '@/components/ui/input'
import { Segmented } from '@/components/ui/segmented'
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select'
import { Dot } from '@/components/chrome'
import { api, notify, useStore } from '@/lib/store'
import { hasLatencyPair, nodeLatencyMs, nodeUsable } from '@/lib/model'
import { cn } from '@/lib/utils'
import { STRATEGY_DESC, STRATEGY_LABEL, STRATEGYS, type Strategy } from '@/lib/strategy'

const CITY_REGION: Record<string, string> = {
  香港: 'HK',
  东京: 'JP',
  大阪: 'JP',
  新加坡: 'SG',
  台北: 'TW',
  高雄: 'TW',
  首尔: 'KR',
  洛杉矶: 'US',
  圣何塞: 'US',
  西雅图: 'US',
  法兰克福: 'DE',
  伦敦: 'GB',
}

const REGION_PATTERNS: [string, RegExp][] = [
  ['HK', /(?:^|[\s\-_·|])(HK|HONG\s?KONG)(?:$|[\s\-_·|])|香港/i],
  ['TW', /(?:^|[\s\-_·|])(TW|TAIWAN|TAIPEI)(?:$|[\s\-_·|])|台湾|台北|高雄/i],
  ['JP', /(?:^|[\s\-_·|])(JP|JAPAN|TOKYO|OSAKA)(?:$|[\s\-_·|])|日本|东京|大阪/i],
  ['SG', /(?:^|[\s\-_·|])(SG|SINGAPORE)(?:$|[\s\-_·|])|新加坡|狮城/i],
  ['KR', /(?:^|[\s\-_·|])(KR|KOREA|SEOUL)(?:$|[\s\-_·|])|韩国|首尔/i],
  ['US', /(?:^|[\s\-_·|])(US|USA|SEATTLE|LOS\s?ANGELES|SAN\s?JOSE|NEW\s?YORK)(?:$|[\s\-_·|])|美国|洛杉矶|圣何塞|西雅图|纽约/i],
  ['DE', /(?:^|[\s\-_·|])(DE|GERMANY|FRANKFURT)(?:$|[\s\-_·|])|德国|法兰克福/i],
  ['GB', /(?:^|[\s\-_·|])(GB|UK|LONDON)(?:$|[\s\-_·|])|英国|伦敦/i],
  ['NL', /(?:^|[\s\-_·|])(NL|NETHERLANDS|AMSTERDAM)(?:$|[\s\-_·|])|荷兰|阿姆斯特丹/i],
  ['FR', /(?:^|[\s\-_·|])(FR|FRANCE|PARIS)(?:$|[\s\-_·|])|法国|巴黎/i],
  ['CA', /(?:^|[\s\-_·|])(CA|CANADA|TORONTO)(?:$|[\s\-_·|])|加拿大/i],
  ['AU', /(?:^|[\s\-_·|])(AU|AUSTRALIA|SYDNEY)(?:$|[\s\-_·|])|澳大利亚|悉尼/i],
  ['IN', /(?:^|[\s\-_·|])(IN|INDIA|MUMBAI)(?:$|[\s\-_·|])|印度/i],
  ['RU', /(?:^|[\s\-_·|])(RU|RUSSIA|MOSCOW)(?:$|[\s\-_·|])|俄罗斯/i],
]

function regionOf(name: string) {
  for (const [code, pattern] of REGION_PATTERNS) {
    if (pattern.test(name)) return code
  }
  const city = name.split('·')[1]?.trim() ?? ''
  return CITY_REGION[city] ?? city
}

export function rttTone(ms: number | null): 'good' | 'mid' | 'bad' | 'none' {
  if (ms == null) return 'none'
  if (ms < 300) return 'good'
  if (ms < 800) return 'mid'
  return 'bad'
}

export function rttClass(ms: number | null) {
  const tone = rttTone(ms)
  return tone === 'good' ? 'text-green' : tone === 'mid' ? 'text-amber' : tone === 'bad' ? 'text-destructive' : 'text-faint'
}

/** 延迟读数：<300ms 绿、<800ms 琥珀、其余红。 */
export function Rtt({ ms, measured }: { ms: number | null; measured?: boolean }) {
  if (ms == null) return <span className="font-mono text-xs text-faint">—</span>
  const tone = rttTone(ms)
  return (
    <span
      className={cn('inline-flex items-center gap-1.5 whitespace-nowrap font-mono text-xs tabular-nums', rttClass(ms))}
      title={measured ? '最近一次节点探测值' : '内核握手 RTT'}
    >
      <Dot tone={tone === 'good' ? 'ok' : tone === 'mid' ? 'warn' : 'err'} />
      {measured && <span className="text-[10px] text-faint">测</span>}
      {ms}
      <span className="text-[10px] opacity-80">ms</span>
    </span>
  )
}

function metricReadout(value: api.NodeInfo['ping']) {
  if (!value) return { text: '—', className: 'text-faint', unit: false, title: '尚未探测' }
  if (value.ok && value.ms != null) {
    return { text: `${value.ms}`, className: rttClass(value.ms), unit: true, title: '' }
  }
  return {
    text: value.timeout ? '超时' : '失败',
    className: 'text-destructive/80',
    unit: false,
    title: value.error ?? '',
  }
}

export function nodeLatencyTone(node: api.NodeInfo): 'ok' | 'warn' | 'err' | 'idle' {
  if (!hasLatencyPair(node)) return 'idle'
  if (node.urltest) return node.urltest.ok ? 'ok' : node.ping?.ok ? 'warn' : 'err'
  return node.ping?.ok ? 'ok' : 'err'
}

/** TsuLab 双指标延迟：Ping（ICMP）与 URLTest（经节点访问 gstatic 204）。固定列宽让标签与数值紧凑对齐。 */
export function NodeLatencyPair({ node, className }: { node: api.NodeInfo; className?: string }) {
  const ping = metricReadout(node.ping)
  const url = metricReadout(node.urltest)
  return (
    <span className={cn('inline-grid shrink-0 grid-cols-[68px_92px] items-baseline gap-2 whitespace-nowrap font-mono text-[11px] tabular-nums', className)}>
      <span
        className="inline-flex items-baseline gap-1"
        title={`Ping：ICMP 往返延迟${ping.title ? `（${ping.title}）` : ''}`}
      >
        <span className="w-[23px] shrink-0 font-sans text-[10px] text-muted-foreground">Ping</span>
        <span className="inline-flex items-baseline gap-0.5">
          <span className={ping.className}>{ping.text}</span>
          {ping.unit && <span className="text-[9.5px] text-faint">ms</span>}
        </span>
      </span>
      <span
        className="inline-flex items-baseline gap-1"
        title={`URLTest：经节点访问 gstatic 204 的 HTTPS 延迟${url.title ? `（${url.title}）` : ''}`}
      >
        <span className="w-[42px] shrink-0 font-sans text-[10px] text-muted-foreground">URLTest</span>
        <span className="inline-flex items-baseline gap-0.5">
          <span className={url.className}>{url.text}</span>
          {url.unit && <span className="text-[9.5px] text-faint">ms</span>}
        </span>
      </span>
    </span>
  )
}

/** 表头已拆分的 Ping / URLTest 数值列，列宽与 NodeLatencyPair 保持一致。 */
export function NodeLatencyCells({ node, className }: { node: api.NodeInfo; className?: string }) {
  const ping = metricReadout(node.ping)
  const url = metricReadout(node.urltest)
  return (
    <span className={cn('inline-grid shrink-0 grid-cols-[68px_92px] items-baseline gap-2 whitespace-nowrap font-mono text-[11px] tabular-nums', className)}>
      <span
        className="inline-flex items-baseline gap-0.5"
        title={`Ping：ICMP 往返延迟${ping.title ? `（${ping.title}）` : ''}`}
      >
        <span className={ping.className}>{ping.text}</span>
        {ping.unit && <span className="text-[9.5px] text-faint">ms</span>}
      </span>
      <span
        className="inline-flex items-baseline gap-0.5"
        title={`URLTest：经节点访问 gstatic 204 的 HTTPS 延迟${url.title ? `（${url.title}）` : ''}`}
      >
        <span className={url.className}>{url.text}</span>
        {url.unit && <span className="text-[9.5px] text-faint">ms</span>}
      </span>
    </span>
  )
}

export function SortHeader({
  label,
  active,
  dir,
  onClick,
  className,
}: {
  label: string
  active: boolean
  dir: 'asc' | 'desc' | null
  onClick: () => void
  className?: string
}) {
  const next = dir === 'asc' ? '降序' : '升序'
  return (
    <button
      type="button"
      onClick={onClick}
      title={`按 ${label}${label === '节点' ? '名称' : '延迟'}${next}排列`}
      className={cn(
        'inline-flex items-center gap-1 whitespace-nowrap text-[10.5px] font-medium tracking-[.04em] transition-colors hover:text-foreground',
        active ? 'text-foreground' : 'text-faint',
        className,
      )}
    >
      {label}
      {active && dir === 'asc' ? (
        <ArrowUp className="size-3" />
      ) : active && dir === 'desc' ? (
        <ArrowDown className="size-3" />
      ) : (
        <ArrowUpDown className="size-3 opacity-40" />
      )}
    </button>
  )
}

/* ── 出口节点选择 ─────────────────────────────────────────────────────── */

type PickerSortKey = 'name' | 'ping' | 'urltest'
type PickerSortState = { key: PickerSortKey; dir: 'asc' | 'desc' } | null

export function NodePicker({
  open,
  onOpenChange,
  lane,
  laneName,
  onSwitched,
}: {
  open: boolean
  onOpenChange: (v: boolean) => void
  lane: string | null
  laneName: string
  onSwitched: () => void
}) {
  const { nodes, nodesProbing, nodesProbed, probingNode, probeNodes, probeNode, runBusy, busy, fields, status, gatewayTools, online, pilot } = useStore()
  const [query, setQuery] = useState('')
  const [region, setRegion] = useState('all')
  const [protocol, setProtocol] = useState('all')
  const [source, setSource] = useState<'all' | 'manual' | 'sub'>('all')
  const [onlyUsable, setOnlyUsable] = useState(false)
  const [sort, setSort] = useState<PickerSortState>(null)
  const [switching, setSwitching] = useState<string | null>(null)
  const [savingStrategy, setSavingStrategy] = useState(false)
  const listRef = useRef<HTMLDivElement | null>(null)
  const currentRowRef = useRef<HTMLDivElement | null>(null)

  useEffect(() => {
    if (open) {
      setQuery('')
      setRegion('all')
      setProtocol('all')
      setSource('all')
      setOnlyUsable(false)
      setSort(null)
      setSwitching(null)
    }
  }, [open])

  const toggleSort = (key: PickerSortKey) => {
    setSort((cur) => (cur?.key === key ? { key, dir: cur.dir === 'asc' ? 'desc' : 'asc' } : { key, dir: 'asc' }))
  }

  const runtimeExits = status?.exits ? new Set(status.exits) : null
  const current = lane
    ? (status?.lanes.find((item) => item.name === lane)?.exit ?? fields?.lanes[lane])
    : (status?.active ?? fields?.active)
  const strategy = lane ? (api.getStrategy(lane) as Strategy) : 'manual'

  const protocols = useMemo(
    () => [...new Set(nodes.map((n) => n.protocol ?? n.transport).filter(Boolean))].sort(),
    [nodes],
  )

  const regions = useMemo(() => {
    const counts = new Map<string, number>()
    for (const n of nodes) {
      const r = regionOf(n.name)
      if (!r) continue
      counts.set(r, (counts.get(r) ?? 0) + 1)
    }
    return [...counts.entries()].sort((a, b) => b[1] - a[1])
  }, [nodes])

  const hasFilters = query.trim() !== '' || region !== 'all' || protocol !== 'all' || source !== 'all' || onlyUsable
  const clearFilters = () => {
    setQuery('')
    setRegion('all')
    setProtocol('all')
    setSource('all')
    setOnlyUsable(false)
  }

  const locateCurrent = () => {
    clearFilters()
    requestAnimationFrame(() => {
      currentRowRef.current?.scrollIntoView({ block: 'center', behavior: 'smooth' })
    })
  }

  const sorted = useMemo(() => {
    const q = query.trim().toLowerCase()
    const filtered = nodes.filter((n) => {
      if (region !== 'all' && regionOf(n.name) !== region) return false
      if (protocol !== 'all' && (n.protocol ?? n.transport) !== protocol) return false
      if (source === 'manual' && n.subscribed) return false
      if (source === 'sub' && !n.subscribed) return false
      if (onlyUsable) {
        const isLoaded = runtimeExits === null || runtimeExits.has(n.name)
        if (n.supported === false || !isLoaded || !nodeUsable(n)) return false
      }
      if (!q) return true
      const srcText = n.subscribed ? '订阅 sub' : '手动 manual'
      return `${n.name} ${n.protocol ?? ''} ${n.transport} ${regionOf(n.name)} ${srcText}`.toLowerCase().includes(q)
    })
    if (sort?.key === 'name') {
      const direction = sort.dir === 'asc' ? 1 : -1
      return [...filtered].sort((a, b) => a.name.localeCompare(b.name, 'zh-CN') * direction)
    }
    if (sort) {
      const direction = sort.dir === 'asc' ? 1 : -1
      const metricOf = (node: api.NodeInfo) => {
        const metric = sort.key === 'ping' ? node.ping : node.urltest
        return metric?.ok && metric.ms != null ? metric.ms : null
      }
      return [...filtered].sort((a, b) => {
        const av = metricOf(a)
        const bv = metricOf(b)
        if (av == null) return bv == null ? a.name.localeCompare(b.name, 'zh-CN') : 1
        if (bv == null) return -1
        return (av - bv) * direction || a.name.localeCompare(b.name, 'zh-CN')
      })
    }
    return [...filtered].sort((a, b) => {
      const ua = nodeUsable(a)
      const ub = nodeUsable(b)
      if (ua !== ub) return ua ? -1 : 1
      return (nodeLatencyMs(a) ?? 9999) - (nodeLatencyMs(b) ?? 9999)
    })
  }, [nodes, query, region, protocol, source, onlyUsable, runtimeExits, sort])

  const changeStrategy = async (next: Strategy) => {
    if (!lane || next === strategy || savingStrategy) return
    setSavingStrategy(true)
    try {
      const r = await runBusy(() => api.setStrategy(lane, next))
      if (!r.ok) return notify('操作失败', r.error, 'error')
      notify(`${laneName} 策略已改为「${STRATEGY_LABEL[next]}」`, STRATEGY_DESC[next], 'success', 3600)
      onSwitched()
    } catch (e) {
      notify('操作失败', e instanceof Error ? e.message : undefined, 'error')
    } finally {
      setSavingStrategy(false)
    }
  }

  const doSwitch = async (name: string) => {
    if (busy || switching) return
    if (lane && strategy !== 'manual') {
      notify('请先改为手动策略', '自动选择 / 故障转移策略下由选点管理器切换节点', 'warning')
      return
    }
    setSwitching(name)
    try {
      const r = await runBusy(() => api.switchExit(lane, name))
      notify(r.applyError || r.applying ? '出口已保存' : '已切换出口', r.applyError ?? `${laneName} → ${name}`, r.applyError ? 'warning' : 'success')
      onOpenChange(false)
      onSwitched()
    } catch (e) {
      notify('操作失败', e instanceof Error ? e.message : undefined, 'error')
    } finally {
      setSwitching(null)
    }
  }

  return (
    <Dialog open={open} onOpenChange={(v) => { if (!busy && !switching) onOpenChange(v) }}>
      <DialogContent className="w-[min(780px,calc(100vw-32px))]">
        <DialogHeader>
          <DialogTitle>{pilot ? 'TsuLab · 选择节点' : lane ? `${laneName} · 选择出口` : '漏网之鱼 · 选择默认出口'}</DialogTitle>
          <DialogDescription>当前 {current ?? '—'} · {pilot ? '延迟取自后台静默探测，切换不触发测速。' : '点击节点立即切换；延迟标「测」为最近一次节点探测值。'}</DialogDescription>
        </DialogHeader>
        <DialogBody>
          {lane && gatewayTools && (
            <div className="mb-2.5 flex items-center gap-2 rounded-lg bg-secondary px-2.5 py-2">
              <span className="shrink-0 text-[11.5px] text-muted-foreground">选点策略</span>
              <Segmented
                ariaLabel={`${laneName} 选点策略`}
                value={strategy}
                options={STRATEGYS.map((s) => ({ value: s, label: STRATEGY_LABEL[s] }))}
                onChange={(v) => void changeStrategy(v)}
                size="sm"
                className="ml-auto"
              />
            </div>
          )}
          {lane && gatewayTools && (
            <div className="mb-2.5 flex items-start gap-1.5 px-0.5 text-[11.5px] leading-relaxed text-muted-foreground">
              <span className="mt-[7px]"><Dot tone={strategy === 'manual' ? 'idle' : 'acc'} /></span>
              <span><b className="font-medium text-fg-2">{STRATEGY_LABEL[strategy]}</b> · {STRATEGY_DESC[strategy]}</span>
            </div>
          )}

          <div className="mb-2 flex flex-wrap items-center gap-1.5">
            <div className="relative min-w-[180px] flex-1">
              <Search className="pointer-events-none absolute left-2.5 top-1/2 size-3.5 -translate-y-1/2 text-muted-foreground" />
              <Input
                value={query}
                onChange={(e) => setQuery(e.target.value)}
                placeholder="搜索节点、地区、协议或地址…"
                className="pl-8 pr-8"
                autoFocus
              />
              {query && (
                <button
                  type="button"
                  aria-label="清除搜索"
                  onClick={() => setQuery('')}
                  className="absolute right-1 top-1/2 grid size-6 -translate-y-1/2 place-items-center rounded-md text-muted-foreground hover:bg-secondary hover:text-foreground"
                >
                  <X className="size-3.5" />
                </button>
              )}
            </div>
            {protocols.length > 1 && (
              <Select value={protocol} onValueChange={setProtocol}>
                <SelectTrigger aria-label="筛选协议" className="w-[116px] shrink-0">
                  <SelectValue placeholder="全部协议" />
                </SelectTrigger>
                <SelectContent>
                  <SelectItem value="all">全部协议</SelectItem>
                  {protocols.map((p) => (
                    <SelectItem key={p} value={p}>{p}</SelectItem>
                  ))}
                </SelectContent>
              </Select>
            )}
            <Select value={source} onValueChange={(v) => setSource(v as 'all' | 'manual' | 'sub')}>
              <SelectTrigger aria-label="筛选来源" className="w-[92px] shrink-0">
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                <SelectItem value="all">全部来源</SelectItem>
                <SelectItem value="manual">仅手动</SelectItem>
                <SelectItem value="sub">仅订阅</SelectItem>
              </SelectContent>
            </Select>
            <Button
              variant={onlyUsable ? 'default' : 'secondary'}
              size="sm"
              onClick={() => setOnlyUsable((v) => !v)}
              title="仅显示当前探测可用的节点"
            >
              仅可用
            </Button>
            <Button variant="secondary" size="sm" disabled={nodesProbing || probingNode !== null} onClick={() => void probeNodes()}>
              {nodesProbing ? '测速中…' : '全部测速'}
            </Button>
          </div>

          {regions.length > 0 && (
            <div className="mb-2 flex flex-wrap items-center gap-1">
              <button
                type="button"
                onClick={() => setRegion('all')}
                className={cn('inline-flex h-[22px] items-center gap-1 rounded-md px-2 text-[11.5px] transition-colors', region === 'all' ? 'bg-primary-soft font-medium text-primary' : 'bg-secondary text-muted-foreground hover:text-foreground')}
              >
                全部 <span className="font-mono text-[10.5px] opacity-60">{nodes.length}</span>
              </button>
              {regions.map(([r, n]) => (
                <button
                  key={r}
                  type="button"
                  onClick={() => setRegion(r)}
                  className={cn('inline-flex h-[22px] items-center gap-1 rounded-md px-2 text-[11.5px] transition-colors', region === r ? 'bg-primary-soft font-medium text-primary' : 'bg-secondary text-muted-foreground hover:text-foreground')}
                >
                  {r} <span className="font-mono text-[10.5px] opacity-60">{n}</span>
                </button>
              ))}
              {hasFilters && (
                <button
                  type="button"
                  onClick={clearFilters}
                  className="ml-auto inline-flex h-[22px] items-center gap-1 rounded-md px-2 text-[11px] text-primary hover:bg-primary-soft"
                >
                  清除筛选 · {sorted.length}/{nodes.length}
                </button>
              )}
            </div>
          )}

          {pilot && sorted.length > 0 && (
            <div className="mb-1 hidden grid-cols-[minmax(0,1fr)_96px_168px_32px] items-center gap-2 border-b border-line-2 px-2 pb-1.5 text-[10.5px] font-medium tracking-[.04em] text-faint sm:grid">
              <SortHeader
                label="节点"
                active={sort?.key === 'name'}
                dir={sort?.key === 'name' ? sort.dir : null}
                onClick={() => toggleSort('name')}
                className="justify-self-start"
              />
              <span className="text-center">协议</span>
              <span className="grid grid-cols-[68px_92px] items-center gap-2">
                <SortHeader
                  label="Ping"
                  active={sort?.key === 'ping'}
                  dir={sort?.key === 'ping' ? sort.dir : null}
                  onClick={() => toggleSort('ping')}
                  className="justify-self-start"
                />
                <SortHeader
                  label="URLTest"
                  active={sort?.key === 'urltest'}
                  dir={sort?.key === 'urltest' ? sort.dir : null}
                  onClick={() => toggleSort('urltest')}
                  className="justify-self-start"
                />
              </span>
              <span className="text-center">测试</span>
            </div>
          )}

          <div ref={listRef} className="-mx-1 max-h-[min(50vh,420px)] overflow-y-auto px-0.5">
            {nodesProbing && nodes.length === 0 && <p className="py-8 text-center text-xs text-muted-foreground">正在探测全部节点…</p>}
            {!nodesProbing && sorted.length === 0 && (
              <div className="py-8 text-center text-xs text-muted-foreground">
                <p>没有匹配的节点</p>
                {hasFilters && (
                  <Button size="sm" variant="secondary" className="mt-2.5" onClick={clearFilters}>
                    清除筛选
                  </Button>
                )}
              </div>
            )}
            {sorted.map((n) => {
              const isCurrent = current === n.name
              const isLoaded = runtimeExits === null || runtimeExits.has(n.name)
              const isSwitching = switching === n.name
              const usable = online && n.supported !== false && isLoaded
              const testing = probingNode?.name === n.name ? probingNode : null
              const testDisabled = !online || nodesProbing || probingNode !== null
              const disabled = !usable || busy || isCurrent || (lane !== null && strategy !== 'manual')
              const latencyTone = pilot && n.supported !== false ? nodeLatencyTone(n) : null
              const dotTone = !nodesProbed
                ? 'idle'
                : latencyTone && latencyTone !== 'idle'
                  ? latencyTone
                  : n.ok
                    ? isLoaded
                      ? 'ok'
                      : 'warn'
                    : latencyTone === null
                      ? 'err'
                      : 'idle'
              const statusNode = isCurrent ? (
                <span className="inline-flex items-center gap-1 whitespace-nowrap text-[11px] text-primary">
                  <Check className="size-3.5 shrink-0" /> 使用中
                </span>
              ) : isSwitching ? (
                <span className="whitespace-nowrap text-[11px] text-muted-foreground">切换中…</span>
              ) : !isLoaded ? (
                <span className="whitespace-nowrap text-[11px] text-amber">重启后可用</span>
              ) : null
              return (
                <div
                  key={n.name}
                  ref={isCurrent ? currentRowRef : undefined}
                  className={cn('flex items-center', pilot ? 'gap-1' : 'gap-0')}
                >
                  <button
                    type="button"
                    disabled={disabled}
                    onClick={() => void doSwitch(n.name)}
                    className={cn(
                      'grid min-h-10 min-w-0 flex-1 grid-cols-[minmax(0,1fr)_168px] items-center gap-2 rounded-lg px-2 py-1 text-left text-[12.5px] transition-colors sm:grid-cols-[minmax(0,1fr)_96px_168px]',
                      usable && !disabled ? 'hover:bg-secondary' : '',
                      isCurrent ? 'bg-primary-soft' : '',
                      usable ? 'text-foreground' : 'text-muted-foreground/70',
                      disabled ? 'cursor-default' : '',
                    )}
                  >
                    <span className="flex min-w-0 items-center gap-2">
                      <Dot tone={dotTone} />
                      <span className="min-w-0 flex-1 truncate font-medium" title={n.name}>{n.name}</span>
                      {statusNode && <span className="ml-1 flex shrink-0 items-center">{statusNode}</span>}
                    </span>
                    <span className="hidden justify-center sm:flex">
                      <Badge plain className="max-w-[92px] justify-center truncate">{n.protocol ?? n.transport}</Badge>
                    </span>
                    {n.reason || n.supported === false ? (
                      <span className="truncate text-[11.5px] text-muted-foreground" title={n.reason || '参数不兼容'}>
                        {n.reason || '参数不兼容'}
                      </span>
                    ) : testing ? (
                      <span className="inline-flex items-center gap-1 whitespace-nowrap text-[11.5px] text-muted-foreground">
                        <RefreshCw className="size-3 animate-spin" /> 测速中 {testing.round}/{testing.total}…
                      </span>
                    ) : pilot ? (
                      <NodeLatencyCells node={n} />
                    ) : (
                      <span className="inline-flex items-baseline justify-end whitespace-nowrap font-mono text-[11.5px] tabular-nums">
                        {!nodesProbed && !n.ok ? (
                          <span className="text-[11.5px] text-faint">未探测</span>
                        ) : n.ok ? (
                          <span className={rttClass(n.rtt_ms)}>{n.method} {n.rtt_ms ?? '—'} ms</span>
                        ) : (
                          <span className="text-[11.5px] text-destructive/80">未测通</span>
                        )}
                      </span>
                    )}
                  </button>
                  {pilot && (
                    <Button
                      variant="ghost"
                      size="icon-sm"
                      className="w-8 shrink-0"
                      disabled={n.supported === false || testDisabled}
                      onClick={() => void probeNode(n.name)}
                      title="测试此节点（Ping / URLTest）"
                      aria-label={`测试节点 ${n.name}`}
                    >
                      <RefreshCw className={cn('size-3.5', (testing || n.measuring) && 'animate-spin')} />
                    </Button>
                  )}
                </div>
              )
            })}
          </div>
        </DialogBody>
        <DialogFooter>
          <span className="mr-auto hidden max-w-[300px] text-[11px] leading-snug text-muted-foreground sm:inline">
            {pilot ? `共 ${nodes.length} 个节点 · 只影响新连接` : lane && strategy !== 'manual'
              ? '当前策略为自动选择/故障转移，改为「手动选择」后才能固定节点'
              : '不可用节点沉底 · 切换已运行的分流组即时生效'}
          </span>
          {current && (
            <Button variant="ghost" size="sm" onClick={locateCurrent}>
              <LocateFixed className="size-3.5" /> 定位当前
            </Button>
          )}
          <Button variant="secondary" onClick={() => onOpenChange(false)}>关闭</Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}

/* ── 分流预览 ─────────────────────────────────────────────────────────── */

export interface PreviewResult {
  address: string
  rule: string
  target: string
  configured?: string
  running?: string
  dns?: string
  caveat?: string
  locate?: { group?: string; rule?: string }
}

export function PreviewDialog({
  open,
  onOpenChange,
  initial,
  onLocate,
}: {
  open: boolean
  onOpenChange: (v: boolean) => void
  initial: string
  onLocate: (target?: { group?: string; rule?: string }) => void
}) {
  const [addr, setAddr] = useState(initial)
  const [result, setResult] = useState<PreviewResult | null>(null)
  const [error, setError] = useState('')
  const [busy, setBusy] = useState(false)

  useEffect(() => {
    if (open) {
      setAddr(initial)
      setResult(null)
      setError('')
    }
  }, [open, initial])

  const run = async () => {
    const name = addr.trim()
    if (!name) return
    setError('')
    setBusy(true)
    try {
      const p = await api.preview(name)
      const target = p.target.trim()
      setResult({
        address: p.address,
        rule: p.rule,
        target: p.group,
        configured: p.configured ?? undefined,
        running: p.running ?? undefined,
        dns: p.dns ?? undefined,
        caveat: p.caveat ?? undefined,
        locate: target ? { group: target, rule: p.rule } : undefined,
      })
    } catch (e) {
      setError(e instanceof Error ? e.message : '预览失败')
      setResult(null)
    } finally {
      setBusy(false)
    }
  }

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="w-[min(480px,calc(100vw-32px))]">
        <DialogHeader>
          <DialogTitle className="flex items-center gap-1.5">
            <RouteIcon className="size-4 text-primary" /> 分流预览
          </DialogTitle>
          <DialogDescription>按已保存配置匹配规则，单独列出内核报告的运行中节点，不改动任何状态。</DialogDescription>
        </DialogHeader>
        <DialogBody>
          <form
            className="flex items-center gap-1.5"
            onSubmit={(e) => {
              e.preventDefault()
              void run()
            }}
          >
            <div className="relative min-w-0 flex-1">
              <Search className="pointer-events-none absolute left-2.5 top-1/2 size-3.5 -translate-y-1/2 text-muted-foreground" />
              <Input
                value={addr}
                onChange={(e) => setAddr(e.target.value)}
                placeholder="域名或 IPv4，如 www.example.org"
                className="pl-8 pr-8 font-mono text-xs"
              />
              {addr && (
                <button
                  type="button"
                  aria-label="清除"
                  onClick={() => setAddr('')}
                  className="absolute right-1 top-1/2 grid size-6 -translate-y-1/2 place-items-center rounded-md text-muted-foreground hover:bg-secondary hover:text-foreground"
                >
                  <X className="size-3.5" />
                </button>
              )}
            </div>
            <Button type="submit" variant="default" disabled={busy}>
              {busy ? '预览中…' : '预览'}
            </Button>
          </form>
          {error && <p className="mt-2 text-xs text-destructive">{error}</p>}
          {result && (
            <div className="mt-3 rounded-[10px] border border-line-2 bg-card-2 p-3 text-xs">
              {(
                [
                  ['地址', result.address],
                  ['命中规则', result.rule],
                  ['分流目标', result.target],
                  ['已保存节点', result.configured],
                  ['运行中节点', result.running],
                  ['网关 DNS', result.dns],
                ] as const
              )
                .filter(([, v]) => v)
                .map(([k, v]) => (
                  <div key={k} className="flex items-baseline gap-3 py-0.5">
                    <span className="w-[68px] shrink-0 text-[11.5px] text-muted-foreground">{k}</span>
                    <span className="min-w-0 flex-1 truncate font-mono text-[11.5px] text-fg-2">{v}</span>
                  </div>
                ))}
              {result.caveat && <p className="pt-1.5 text-[11.5px] leading-snug text-amber">{result.caveat}</p>}
            </div>
          )}
        </DialogBody>
        <DialogFooter>
          <Button variant="secondary" onClick={() => onOpenChange(false)}>关闭</Button>
          {result?.locate && (
            <Button
              variant="default"
              onClick={() => {
                onLocate(result.locate)
                onOpenChange(false)
              }}
            >
              <Check className="size-3.5" /> 定位到规则
            </Button>
          )}
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}

/* ── 待确认改动 ───────────────────────────────────────────────────────── */

export function PendingDialog({ open, onOpenChange }: { open: boolean; onOpenChange: (v: boolean) => void }) {
  const { pendingChanges, gatewayTools, localConfig, busy, runBusy, restarting, restartNeedsAdmin } = useStore()
  const restart = async () => {
    try {
      await runBusy(api.restartKernel)
      onOpenChange(false)
    } catch (error) {
      notify('重新加载失败', error instanceof Error ? error.message : undefined, 'error')
    }
  }
  const restartCommand = gatewayTools ? 'tsu restart' : '重启 Yamabiko 进程'
  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent>
        <DialogHeader>
          <DialogTitle>有改动等待重启</DialogTitle>
          <DialogDescription>
            {restarting ? '正在重新加载已保存的配置。' : '以下配置已保存，等待内核应用。'}
            {restartNeedsAdmin && ' 重新加载 TUN 需要 Windows 管理员授权。'}
          </DialogDescription>
        </DialogHeader>
        <DialogBody>
          <div className="flex flex-wrap gap-1.5">
            {pendingChanges.map((c) => (
              <span key={c} className="inline-flex h-6 items-center gap-1.5 rounded-md bg-amber-soft px-2 text-[11.5px] font-medium text-amber">
                <Dot tone="warn" />
                {c}
              </span>
            ))}
          </div>
          {!localConfig && (
            <div className="mt-3 flex items-center justify-between gap-2 rounded-lg bg-secondary py-1.5 pl-3 pr-1.5">
              <code className="font-mono text-[12.5px] text-green">{restartCommand}</code>
              <Button
                size="sm"
                variant="secondary"
                onClick={() => {
                  void navigator.clipboard?.writeText(restartCommand).then(
                    () => notify('已复制', restartCommand, 'success', 1600),
                    () => notify('复制失败', restartCommand, 'warning'),
                  )
                }}
              >
                <Copy className="size-3" /> 复制
              </Button>
            </div>
          )}
        </DialogBody>
        <DialogFooter>
          <Button variant="secondary" onClick={() => onOpenChange(false)}>稍后处理</Button>
          {localConfig && (
            <Button variant="default" disabled={busy || restarting} onClick={() => void restart()}>
              {restarting ? '正在重新加载…' : '重新加载'}
            </Button>
          )}
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}

/* ── 通用确认框（替代旧版滑动确认；危险操作用红色确认按钮） ─────────────── */

export function ConfirmDialog({
  open,
  onOpenChange,
  title,
  description,
  children,
  confirmLabel = '确认',
  danger = false,
  onConfirm,
}: {
  open: boolean
  onOpenChange: (v: boolean) => void
  title: string
  description?: ReactNode
  children?: ReactNode
  confirmLabel?: string
  danger?: boolean
  onConfirm: () => Promise<void | boolean> | void | boolean
}) {
  const [pending, setPending] = useState(false)
  useEffect(() => {
    if (!open) setPending(false)
  }, [open])
  const run = async () => {
    if (pending) return
    setPending(true)
    try {
      const ok = await onConfirm()
      if (ok !== false) onOpenChange(false)
    } catch {
      /* 失败时保持弹窗打开，由调用方提示错误 */
    } finally {
      setPending(false)
    }
  }
  return (
    <Dialog open={open} onOpenChange={(v) => { if (!pending) onOpenChange(v) }}>
      <DialogContent>
        <DialogHeader>
          <DialogTitle>{title}</DialogTitle>
          {description && <DialogDescription>{description}</DialogDescription>}
        </DialogHeader>
        {children && <DialogBody>{children}</DialogBody>}
        <DialogFooter>
          <Button variant="secondary" disabled={pending} onClick={() => onOpenChange(false)}>取消</Button>
          <Button variant={danger ? 'destructive' : 'default'} disabled={pending} onClick={() => void run()}>
            {pending ? '处理中…' : confirmLabel}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}