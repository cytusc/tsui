import { useMemo, useState, type ReactNode } from 'react'
import { LayoutGrid, List as ListIcon, Play, Plus, RefreshCw, Replace, Search, Trash2, X } from 'lucide-react'
import { Dot, PageHead } from '@/components/chrome'
import { ConfirmDialog, NodeLatencyCells, NodeLatencyPair, Rtt, SortHeader, nodeLatencyTone, rttClass } from '@/components/dialogs'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { Empty, ListCard, ListFoot, ListHead } from '@/components/ui/card'
import {
  Dialog,
  DialogBody,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog'
import { Input, Textarea } from '@/components/ui/input'
import { Segmented } from '@/components/ui/segmented'
import { Select, SelectContent, SelectItem, SelectTrigger, SelectValue } from '@/components/ui/select'
import { Skeleton } from '@/components/ui/skeleton'
import { api, notify, useStore } from '@/lib/store'
import { hasLatencyPair, nodeLatencyMs, nodeUsable } from '@/lib/model'
import { cn } from '@/lib/utils'
import type { NodeInfo } from '@/lib/api'

function Stat({ label, children, hint }: { label: string; children: ReactNode; hint?: ReactNode }) {
  return (
    <div className="min-w-0 bg-card px-3.5 py-3">
      <div className="text-[11.5px] text-muted-foreground">{label}</div>
      <div className="mt-1 flex min-h-7 items-baseline gap-1.5">{children}</div>
      {hint && <div className="mt-0.5 truncate text-[11.5px] text-muted-foreground">{hint}</div>}
    </div>
  )
}

type NodeView = 'list' | 'card'
type NodeSortKey = 'name' | 'ping' | 'urltest'
type NodeSortState = { key: NodeSortKey; dir: 'asc' | 'desc' } | null
const NODE_VIEW_KEY = 'tsu.provider.nodeView'

function readNodeView(): NodeView {
  try {
    return localStorage.getItem(NODE_VIEW_KEY) === 'card' ? 'card' : 'list'
  } catch {
    return 'list'
  }
}

type NodeProbingState = { round: number; total: number } | null

function probePending(node: NodeInfo, nodesProbed: boolean, probing: boolean, testing: NodeProbingState = null) {
  if (testing || node.measuring) return true
  return Boolean(probing && nodesProbed && !node.ok && node.probe !== 'flaky')
}

function probeDotTone(
  node: NodeInfo,
  nodesProbed: boolean,
  probing: boolean,
  testing: NodeProbingState = null,
  pilot = false,
): 'idle' | 'ok' | 'warn' | 'err' {
  if (!nodesProbed || testing || node.measuring) return 'idle'
  if (pilot && node.supported !== false) {
    return hasLatencyPair(node) ? nodeLatencyTone(node) : 'idle'
  }
  if (probePending(node, nodesProbed, probing, testing)) return 'idle'
  if (node.probe === 'flaky') return 'warn'
  return node.ok ? 'ok' : 'err'
}

function dualStatus(node: NodeInfo, online: boolean, nodesProbed: boolean, testing: NodeProbingState = null) {
  if (testing || node.measuring) {
    return {
      label: testing ? `测速中 ${testing.round}/${testing.total}…` : '测速中…',
      tone: 'text-muted-foreground',
    }
  }
  if (!nodesProbed) return { label: online ? '尚未探测' : '待启动', tone: 'text-faint' }
  const tone = nodeLatencyTone(node)
  if (tone === 'ok') return { label: '可用', tone: 'text-green' }
  if (tone === 'warn') return { label: '仅 Ping 可达', tone: 'text-amber' }
  if (tone === 'idle') return { label: '未检测', tone: 'text-faint' }
  return { label: '未测通', tone: 'text-destructive/80' }
}

function ProbeReadout({
  node,
  online,
  nodesProbed,
  probing,
  testing = null,
}: {
  node: NodeInfo
  online: boolean
  nodesProbed: boolean
  probing: boolean
  testing?: NodeProbingState
}) {
  if (testing) {
    return (
      <span className="inline-flex items-center gap-1 text-[11.5px] text-muted-foreground">
        <RefreshCw className="size-3 animate-spin" /> 测速中 {testing.round}/{testing.total}…
      </span>
    )
  }
  if (!nodesProbed) return <span className="text-[11.5px] text-faint">{online ? '未探测' : '待启动'}</span>
  if (probePending(node, nodesProbed, probing)) {
    return (
      <span className="inline-flex items-center gap-1 text-[11.5px] text-muted-foreground">
        <RefreshCw className="size-3 animate-spin" /> 测速中…
      </span>
    )
  }
  if (node.ok) return <Rtt ms={node.rtt_ms} measured />
  if (node.probe === 'flaky') {
    return (
      <span className="inline-flex items-baseline gap-1.5 whitespace-nowrap text-[11.5px] text-amber" title="本轮 3 次均未测通，保留上次成功结果">
        波动
        {node.last_rtt_ms != null && <span className="font-mono text-[10.5px] text-muted-foreground">上次 {node.last_rtt_ms} ms</span>}
      </span>
    )
  }
  return <span className="text-[11.5px] text-destructive/80">未测通</span>
}

function cardStatus(node: NodeInfo, online: boolean, nodesProbed: boolean, probing: boolean, testing: NodeProbingState = null) {
  if (testing) return { label: `测速中 ${testing.round}/${testing.total}…`, tone: 'text-muted-foreground' }
  if (!nodesProbed) return { label: online ? '尚未探测' : '待启动', tone: 'text-faint' }
  if (probePending(node, nodesProbed, probing)) return { label: '测速中…', tone: 'text-muted-foreground' }
  if (node.ok) return { label: '可用', tone: 'text-green' }
  if (node.probe === 'flaky') return { label: '波动', tone: 'text-amber' }
  return { label: '未测通', tone: 'text-destructive/80' }
}

function CardReadout({
  node,
  nodesProbed,
  probing,
  testing = null,
}: {
  node: NodeInfo
  nodesProbed: boolean
  probing: boolean
  testing?: NodeProbingState
}) {
  if (testing) {
    return <RefreshCw className="size-3 animate-spin text-faint" />
  }
  if (!nodesProbed) return null
  if (probePending(node, nodesProbed, probing)) {
    return <RefreshCw className="size-3 animate-spin text-faint" />
  }
  if (node.ok) {
    return (
      <span className={cn('font-mono text-[14px] font-semibold leading-none tabular-nums', rttClass(node.rtt_ms))}>
        {node.rtt_ms}
        <span className="ml-0.5 text-[10px] font-normal text-faint">ms</span>
      </span>
    )
  }
  if (node.probe === 'flaky') {
    return node.last_rtt_ms != null ? (
      <span className="font-mono text-[11px] tabular-nums text-muted-foreground">上次 {node.last_rtt_ms} ms</span>
    ) : (
      <span className="text-[11px] text-muted-foreground">保留上次结果</span>
    )
  }
  return <span className="text-[11.5px] text-faint">—</span>
}

function formatLocalTime(raw?: string | null): string {
  if (!raw) return '—'
  const date = new Date(raw)
  if (Number.isNaN(date.getTime())) return raw
  return date.toLocaleString('zh-CN', {
    year: 'numeric',
    month: '2-digit',
    day: '2-digit',
    hour: '2-digit',
    minute: '2-digit',
    second: '2-digit',
    hour12: false,
  })
}

export function ProviderView() {
  const {
    provider,
    status: kernelStatus,
    errors,
    runBusy,
    busy,
    online,
    setupRequired,
    pilot,
    localConfig,
    refresh,
    probeNodes,
    probeNode,
    nodes,
    nodesProbing,
    nodesProbed,
    probeProgress,
    probingNode,
    probedAt,
    restartNeedsAdmin,
  } = useStore()
  const [dialog, setDialog] = useState(false)
  const [url, setUrl] = useState('')
  const [error, setError] = useState('')
  const [nodeDialog, setNodeDialog] = useState(false)
  const [nodeUri, setNodeUri] = useState('')
  const [nodeError, setNodeError] = useState('')
  const [nodeView, setNodeView] = useState<NodeView>(readNodeView)
  const [search, setSearch] = useState('')
  const [protocol, setProtocol] = useState('')
  const [source, setSource] = useState<'all' | 'manual' | 'sub'>('all')
  const [removeSubOpen, setRemoveSubOpen] = useState(false)
  const [removeTarget, setRemoveTarget] = useState<NodeInfo | null>(null)
  const [sort, setSort] = useState<NodeSortState>(null)
  const protocols = [...new Set(nodes.map(n => n.protocol ?? n.transport))]
  const visible = nodes.filter((n) => {
    if (protocol && protocols.includes(protocol) && (n.protocol ?? n.transport) !== protocol) return false
    if (source === 'manual' && n.subscribed) return false
    if (source === 'sub' && !n.subscribed) return false
    return n.name.toLowerCase().includes(search.trim().toLowerCase())
  })
  const hasFilters = search.trim() !== '' || (protocol !== '' && protocols.includes(protocol)) || source !== 'all'
  if (sort?.key === 'name') {
    visible.sort((a,b)=>a.name.localeCompare(b.name,'zh-CN')*(sort.dir === 'asc' ? 1 : -1))
  } else if (sort) {
    const direction = sort.dir === 'asc' ? 1 : -1
    const metricOf = (node: NodeInfo) => {
      const metric = sort.key === 'ping' ? node.ping : node.urltest
      return metric?.ok && metric.ms != null ? metric.ms : null
    }
    visible.sort((a,b) => {
      const av = metricOf(a)
      const bv = metricOf(b)
      if (av == null) return bv == null ? a.name.localeCompare(b.name,'zh-CN') : 1
      if (bv == null) return -1
      return (av - bv) * direction || a.name.localeCompare(b.name,'zh-CN')
    })
  }
  const toggleSort = (key: NodeSortKey) => {
    setSort(cur => cur?.key === key ? { key, dir: cur.dir === 'asc' ? 'desc' : 'asc' } : { key, dir: 'asc' })
  }

  const choose = async (node:api.NodeInfo) => {
    try {
      const result = await runBusy(() => api.switchExit(null,node.name,node.id))
      if (result.applyError) notify('切换失败',result.applyError,'error')
      await refresh(['status','fields'])
    } catch (error) {
      notify('切换失败',error instanceof Error ? error.message : undefined,'error')
    }
  }
  const selection = (node:api.NodeInfo) => online && node.supported !== false && (
    <Button size="sm" variant="ghost" disabled={busy || kernelStatus?.active === node.name}
      aria-label={`选择节点 ${node.name}`} onClick={()=>void choose(node)}>
      {kernelStatus?.active === node.name ? '当前' : '选择'}
    </Button>
  )

  const changeNodeView = (next: NodeView) => {
    setNodeView(next)
    try {
      localStorage.setItem(NODE_VIEW_KEY, next)
    } catch {
      /* ignore */
    }
  }

  const stats = useMemo(() => {
    const usable = nodes.filter((n) => n.supported !== false && nodeUsable(n))
    const warn = pilot
      ? nodes.filter((n) => n.supported !== false && hasLatencyPair(n) && !nodeUsable(n) && Boolean(n.ping?.ok)).length
      : 0
    const flaky = nodes.filter((n) => !nodeUsable(n) && n.probe === 'flaky').length
    const bad = pilot
      ? nodes.filter((n) => n.supported !== false && hasLatencyPair(n) && !nodeUsable(n) && !n.ping?.ok).length
      : nodes.filter((n) => n.probe === 'down').length
    const avg = usable.length ? Math.round(usable.reduce((a, n) => a + (nodeLatencyMs(n) ?? 0), 0) / usable.length) : null
    return { ok: usable.length, warn, flaky, bad, avg }
  }, [nodes, pilot])

  const valid = (s: string) => (s.startsWith('https://') || s.startsWith('http://')) && !/\s/.test(s) && s.length <= 4096

  const submit = async () => {
    const s = url.trim()
    setError('')
    if (!valid(s)) return setError('请输入完整 HTTP(S) 地址，不含空格')
    try {
      const r = await runBusy(() => api.subscribe(s))
      notifyNodeSaved(r.nodes == null ? '已保存订阅' : `已保存 ${r.nodes} 个订阅节点`, r)
      setDialog(false)
      setUrl('')
      await refresh(['provider', 'status'])
      void probeNodes(true, true)
    } catch (e) {
      notify('操作失败', e instanceof Error ? e.message : undefined, 'error')
    }
  }

  const update = async () => {
    try {
      const r = await runBusy(() => api.subscribe(''))
      notifyNodeSaved(r.nodes == null ? '已保存订阅' : `已保存 ${r.nodes} 个订阅节点`, r)
      await refresh(['provider'])
      void probeNodes(true, true)
    } catch (e) {
      notify('操作失败', e instanceof Error ? e.message : undefined, 'error')
    }
  }

  const submitNode = async () => {
    setNodeError('')
    if (!nodeUri.trim()) return setNodeError('请粘贴节点链接，每行一条')
    if (new TextEncoder().encode(JSON.stringify({ uri: nodeUri })).length > 256 * 1024) {
      return setNodeError('本批内容超过 256 KiB，请分批导入')
    }
    try {
      const r = await runBusy(() => api.addNodes(nodeUri))
      const skipped = r.skipped ? `，跳过 ${r.skipped} 条重复链接` : ''
      notifyNodeSaved(`已导入 ${r.added} 个节点${skipped}`, r)
      setNodeDialog(false)
      setNodeUri('')
      await refresh(['provider', 'status'])
      void probeNodes(true, true)
    } catch (e) {
      const message = e instanceof Error ? e.message : '添加节点失败'
      setNodeError(message)
      notify('添加节点失败', message, 'error')
    }
  }

  const notifyNodeSaved = (title: string, result: { starting?: boolean; start_error?: string; applying?: boolean; applyError?: string }) => {
    if (result.start_error) {
      notify(title, `启动请求未完成：${result.start_error}`, 'warning')
    } else if (result.starting) {
      notify(title, restartNeedsAdmin ? '已请求启动内核。TUN 模式请确认 Windows 管理员授权。' : '已请求启动内核。', 'success')
    } else {
      notify(title, result.applyError ?? (result.applying ? '等待内核重新加载' : undefined), result.applyError ? 'warning' : 'success')
    }
  }

  const confirmRemoveSub = async () => {
    try {
      const r = await runBusy(() => api.removeSubscription())
      notify(
        r.removed ? `已删除订阅及 ${r.removed} 个订阅节点` : '已删除订阅',
        r.applyError ?? (r.applying ? '等待内核重新加载' : '手动添加的节点已保留'),
        r.applyError ? 'warning' : 'success',
      )
      await refresh(['provider', 'status'])
      return true
    } catch (e) {
      notify('删除订阅失败', e instanceof Error ? e.message : undefined, 'error')
      return false
    }
  }

  const confirmRemoveNode = async () => {
    if (!removeTarget) return false
    const name = removeTarget.name
    try {
      const r = await runBusy(() => api.removeNode(name))
      notify(
        `已删除节点 ${name}`,
        r.applyError ?? (r.applying ? '等待内核重新加载' : undefined),
        r.applyError ? 'warning' : 'success',
      )
      await refresh(['provider', 'status'])
      return true
    } catch (e) {
      notify('删除节点失败', e instanceof Error ? e.message : undefined, 'error')
      return false
    }
  }

  const restart = async () => {
    try {
      await runBusy(() => api.restartKernel())
    } catch (e) {
      notify('内核操作失败', e instanceof Error ? e.message : undefined, 'error')
    }
  }

  const probeMeta = !online
    ? nodes.length > 0
      ? `内核离线 · 已配置 ${nodes.length} 个节点，尚未握手探测`
      : '内核离线 · 可先添加节点或订阅后启动内核'
    : nodesProbing
      ? probeProgress
        ? `已检测 ${probeProgress.round}/${probeProgress.total}`
        : '正在后台检测延迟…'
      : probingNode
        ? `正在测试 ${probingNode.name}`
        : nodesProbed
          ? [
              `${stats.ok} 可用`,
              stats.warn > 0 ? `${stats.warn} 仅 Ping 可达` : '',
              stats.flaky > 0 ? `${stats.flaky} 波动` : '',
              stats.bad > 0 ? `${stats.bad} 未测通` : '',
              `探测于 ${probedAt}`,
            ]
              .filter(Boolean)
              .join(' · ')
          : '后台定时静默探测，5 分钟内复用最近结果'
  const probingLabel = nodesProbing
    ? probeProgress
      ? `${probeProgress.round}/${probeProgress.total}…`
      : '测速中…'
    : online ? '重新探测' : '重新读取'

  return (
    <div className="animate-page-in mx-auto flex w-full max-w-[1160px] flex-col gap-3">
      <PageHead
        hint="管理订阅与手动节点，协议兼容性取决于当前内核"
        actions={
          <>
            {localConfig && !setupRequired && (
              <Button variant="outline" size="sm" disabled={busy} onClick={() => void restart()}>
                <Play className="size-3.5" /> {online ? '重启内核' : '启动内核'}
              </Button>
            )}
            {localConfig && (
              <Button variant="outline" size="sm" onClick={() => { setNodeError(''); setNodeDialog(true) }}>
                <Plus className="size-3.5" /> 添加节点
              </Button>
            )}
            <Button variant="outline" size="sm" disabled={busy || !provider?.configured} onClick={() => void update()}>
              <RefreshCw className={cn('size-3.5', nodesProbing && 'animate-spin')} /> 立即更新
            </Button>
            {localConfig && provider?.configured && (
              <Button variant="outline" size="sm" disabled={busy} className="text-destructive hover:text-destructive" onClick={() => setRemoveSubOpen(true)}>
                <Trash2 className="size-3.5" /> 删除订阅
              </Button>
            )}
            <Button variant="default" size="sm" disabled={!provider} onClick={() => { setError(''); setDialog(true) }}>
              <Replace className="size-3.5" /> {provider?.configured ? '替换订阅' : '添加订阅'}
            </Button>
          </>
        }
      />

      {errors.provider && (
        <div className="flex items-center justify-between gap-3 rounded-xl border border-line bg-amber-soft px-3.5 py-2 text-xs text-amber">
          <span>{errors.provider}</span>
          <Button size="sm" variant="secondary" onClick={() => void refresh(['provider'])}>重新读取</Button>
        </div>
      )}

      <ListCard>
        <div className="grid grid-cols-2 gap-px bg-line-2 md:grid-cols-4">
          <Stat label="订阅状态">
            {provider?.configured ? (
              <span className="inline-flex items-center gap-1.5 text-[12.5px] font-medium text-green"><Dot tone="ok" /> 已配置</span>
            ) : provider ? (
              <span className="text-[12.5px] font-medium text-fg-2">未配置</span>
            ) : errors.provider ? (
              <span className="text-[12.5px] font-medium text-destructive">读取失败</span>
            ) : (
              <Skeleton className="h-3.5 w-14" />
            )}
            <span className="text-[11px] text-faint">地址已隐藏</span>
          </Stat>
          <Stat label="订阅节点" hint="最近一次更新所得">
            <span className="font-mono text-[21px] font-semibold leading-7 tracking-[-.02em]">{provider?.configured ? provider.nodes : '—'}</span>
          </Stat>
          <Stat label="更新于" hint="本地时间">
            <span className="truncate font-mono text-[13.5px] leading-7 text-fg-2" title={provider?.updated ?? undefined}>
              {formatLocalTime(provider?.updated)}
            </span>
          </Stat>
          <Stat label="探测可用" hint={online && nodesProbed ? (stats.avg != null ? `平均 ${stats.avg} ms` : '暂无可用节点') : '尚未探测'}>
            <span className="font-mono text-[21px] font-semibold leading-7 tracking-[-.02em]">{online && nodesProbed ? stats.ok : '—'}</span>
            <span className="font-mono text-[11px] text-muted-foreground">/ {nodes.length || '—'}</span>
          </Stat>
        </div>
      </ListCard>

      <ListCard>
        <ListHead className="flex-wrap gap-x-2 gap-y-1.5">
          <span className="shrink-0">节点探测</span>
          <span className="min-w-0 flex-1 truncate text-[11.5px] font-normal text-muted-foreground">{probeMeta}</span>
          <div className="ml-auto flex shrink-0 items-center gap-1.5">
            <Segmented
              ariaLabel="节点显示视图"
              size="sm"
              value={nodeView}
              onChange={changeNodeView}
              options={[
                {
                  value: 'list',
                  title: '列表视图',
                  label: (
                    <span className="inline-flex items-center gap-1">
                      <ListIcon className="size-3" /> 列表
                    </span>
                  ),
                },
                {
                  value: 'card',
                  title: '卡片视图',
                  label: (
                    <span className="inline-flex items-center gap-1">
                      <LayoutGrid className="size-3" /> 卡片
                    </span>
                  ),
                },
              ]}
            />
            <Button size="sm" variant="secondary" disabled={nodesProbing || probingNode !== null} onClick={() => void probeNodes()}>
              <RefreshCw className={cn('size-3.5', nodesProbing && 'animate-spin')} /> {probingLabel}
            </Button>
          </div>
        </ListHead>
        <div className="flex flex-wrap items-center gap-2 border-b border-line-2 px-3.5 py-2.5">
          <div className="relative min-w-[160px] flex-1">
            <Search className="pointer-events-none absolute left-2.5 top-1/2 size-3.5 -translate-y-1/2 text-muted-foreground" />
            <Input
              aria-label="搜索节点"
              className="pl-8 pr-8"
              placeholder="搜索节点名称…"
              value={search}
              onChange={(e) => setSearch(e.target.value)}
            />
            {search && (
              <button
                type="button"
                aria-label="清除搜索"
                onClick={() => setSearch('')}
                className="absolute right-1 top-1/2 grid size-6 -translate-y-1/2 place-items-center rounded-md text-muted-foreground hover:bg-secondary hover:text-foreground"
              >
                <X className="size-3.5" />
              </button>
            )}
          </div>
          <Select value={protocol && protocols.includes(protocol) ? protocol : '__all__'} onValueChange={(v) => setProtocol(v === '__all__' ? '' : v)}>
            <SelectTrigger aria-label="筛选协议" className="w-[128px] shrink-0">
              <SelectValue placeholder="全部协议" />
            </SelectTrigger>
            <SelectContent>
              <SelectItem value="__all__">全部协议</SelectItem>
              {protocols.map((p) => (
                <SelectItem key={p} value={p}>{p}</SelectItem>
              ))}
            </SelectContent>
          </Select>
          <Select value={source} onValueChange={(v) => setSource(v as 'all' | 'manual' | 'sub')}>
            <SelectTrigger aria-label="筛选来源" className="w-[100px] shrink-0">
              <SelectValue />
            </SelectTrigger>
            <SelectContent>
              <SelectItem value="all">全部来源</SelectItem>
              <SelectItem value="manual">仅手动</SelectItem>
              <SelectItem value="sub">仅订阅</SelectItem>
            </SelectContent>
          </Select>
          {hasFilters && (
            <span className="text-[11.5px] tabular-nums text-muted-foreground">
              匹配 {visible.length} / {nodes.length}
            </span>
          )}
        </div>
        {nodes.length === 0 ? (
          nodesProbing ? (
            nodeView === 'list' ? (
              <div>
                {Array.from({ length: 6 }, (_, i) => (
                  <div key={i} className="flex min-h-[44px] items-center gap-2.5 border-b border-line-2 px-3.5 py-2 last:border-0">
                    <Skeleton className="size-1.5 rounded-full" />
                    <Skeleton className="h-3 w-32" />
                    <Skeleton className="ml-auto h-3 w-14" />
                  </div>
                ))}
              </div>
            ) : (
              <div className="grid grid-cols-1 gap-2.5 p-3 sm:grid-cols-2 xl:grid-cols-3">
                {Array.from({ length: 6 }, (_, i) => (
                  <div key={i} className="flex min-w-0 flex-col gap-2.5 rounded-lg border border-line-2 bg-card-2 px-3 py-2.5">
                    <div className="flex items-center gap-2">
                      <Skeleton className="size-1.5 rounded-full" />
                      <Skeleton className="h-3 w-28" />
                      <Skeleton className="ml-auto h-4 w-10 rounded" />
                    </div>
                    <div className="flex items-center justify-between border-t border-line-2 pt-2">
                      <Skeleton className="h-2.5 w-12" />
                      <Skeleton className="h-3.5 w-14" />
                    </div>
                  </div>
                ))}
              </div>
            )
          ) : (
            <Empty title={online ? '尚未探测节点' : '尚未添加节点'}>
              <div className="mt-3 flex justify-center">
                {localConfig && !online ? (
                  <Button size="sm" onClick={() => { setNodeError(''); setNodeDialog(true) }}>
                    <Plus className="size-3.5" /> 添加节点
                  </Button>
                ) : (
                  <Button size="sm" onClick={() => void probeNodes()}>开始探测</Button>
                )}
              </div>
            </Empty>
          )
        ) : visible.length === 0 ? (
          <Empty title="没有匹配的节点">
            <p className="mt-1 text-xs text-muted-foreground">请尝试调整搜索词或协议筛选条件</p>
            <div className="mt-3 flex justify-center">
              <Button size="sm" variant="secondary" onClick={() => { setSearch(''); setProtocol(''); setSource('all') }}>
                清除筛选
              </Button>
            </div>
          </Empty>
        ) : nodeView === 'list' ? (
          <div>
            <div className={cn(
              'hidden items-center gap-3 border-b border-line-2 bg-card-2/60 px-3.5 py-1.5 text-[10.5px] font-medium tracking-[.04em] text-faint sm:grid',
              pilot
                ? localConfig
                  ? 'sm:grid-cols-[minmax(0,1fr)_124px_168px_56px_32px_32px]'
                  : 'sm:grid-cols-[minmax(0,1fr)_124px_168px_56px_32px]'
                : localConfig
                  ? 'sm:grid-cols-[minmax(0,1fr)_124px_104px_56px_32px]'
                  : 'sm:grid-cols-[minmax(0,1fr)_124px_104px_56px]',
            )}>
              <SortHeader
                label="节点"
                active={sort?.key === 'name'}
                dir={sort?.key === 'name' ? sort.dir : null}
                onClick={() => toggleSort('name')}
                className="justify-self-start"
              />
              <span className="text-center">协议 / 来源</span>
              {pilot ? (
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
              ) : (
                <span className="text-right">延迟 / 状态</span>
              )}
              <span className="text-center">操作</span>
              {pilot && <span className="text-center">测试</span>}
              {localConfig && <span className="text-center">删除</span>}
            </div>
            {visible.map((n) => {
              const testing = probingNode?.name === n.name ? probingNode : null
              const testDisabled = !online || n.supported === false || nodesProbing || probingNode !== null
              const selectButton = selection(n)
              return (
                <div
                  key={n.name}
                  className={cn(
                    'flex min-h-[44px] flex-wrap items-center gap-x-3 gap-y-1.5 border-b border-line-2 px-3.5 py-2 text-[12.5px] transition-colors last:border-0 hover:bg-card-2 sm:grid sm:flex-nowrap',
                    pilot
                      ? localConfig
                        ? 'sm:grid-cols-[minmax(0,1fr)_124px_168px_56px_32px_32px]'
                        : 'sm:grid-cols-[minmax(0,1fr)_124px_168px_56px_32px]'
                      : localConfig
                        ? 'sm:grid-cols-[minmax(0,1fr)_124px_104px_56px_32px]'
                        : 'sm:grid-cols-[minmax(0,1fr)_124px_104px_56px]',
                  )}
                >
                  <span className="flex min-w-0 flex-1 items-center gap-2.5 max-sm:basis-[60%]">
                    <Dot tone={probeDotTone(n, nodesProbed, nodesProbing, testing, pilot)} />
                    <span
                      className={cn('min-w-0 flex-1 truncate', nodesProbed && n.ok ? 'font-medium text-foreground' : 'text-muted-foreground')}
                      title={n.name}
                    >
                      {n.name}
                    </span>
                  </span>
                  <span className="flex shrink-0 justify-center">
                    <Badge plain className="max-w-[120px] justify-center truncate">{n.protocol ?? n.transport} · {n.subscribed ? '订阅' : '手动'}</Badge>
                  </span>
                  <span className="flex shrink-0 items-center justify-end text-right">
                    {n.supported === false ? (
                      <span className="truncate text-xs text-muted-foreground" title={n.reason || '参数不兼容'}>{n.reason || '参数不兼容'}</span>
                    ) : pilot ? (
                      <NodeLatencyCells node={n} />
                    ) : (
                      <ProbeReadout node={n} online={online} nodesProbed={nodesProbed} probing={nodesProbing} testing={testing} />
                    )}
                  </span>
                  <span className="flex shrink-0 items-center justify-center">
                    {selectButton}
                  </span>
                  {pilot && (
                    <span className="flex w-8 shrink-0 justify-center">
                      <Button
                        variant="ghost"
                        size="icon-sm"
                        disabled={testDisabled}
                        onClick={() => void probeNode(n.name)}
                        title="测试此节点（Ping / URLTest）"
                        aria-label={`测试节点 ${n.name}`}
                      >
                        <RefreshCw className={cn('size-3.5', (testing || n.measuring) && 'animate-spin')} />
                      </Button>
                    </span>
                  )}
                  {localConfig && (
                    <span className="flex w-8 shrink-0 justify-center">
                      <Button
                        variant="ghost"
                        size="icon-sm"
                        disabled={busy}
                        className="text-muted-foreground hover:text-destructive"
                        onClick={() => setRemoveTarget(n)}
                        title={`删除节点 ${n.name}`}
                        aria-label={`删除节点 ${n.name}`}
                      >
                        <Trash2 className="size-3.5" />
                      </Button>
                    </span>
                  )}
                </div>
              )
            })}
          </div>
        ) : (
          <div className="grid grid-cols-1 gap-2.5 p-3 sm:grid-cols-2 xl:grid-cols-3">
            {visible.map((n) => {
              const testing = probingNode?.name === n.name ? probingNode : null
              const testDisabled = !online || n.supported === false || nodesProbing || probingNode !== null
              const dual = pilot && n.supported !== false
              const status = n.supported === false
                ? { label: n.reason || '参数不兼容', tone: 'text-muted-foreground' }
                : dual
                  ? dualStatus(n, online, nodesProbed, testing)
                  : cardStatus(n, online, nodesProbed, nodesProbing, testing)
              const tone = dual ? nodeLatencyTone(n) : null
              const pending = probePending(n, nodesProbed, nodesProbing, testing)
              return (
                <div
                  key={n.name}
                  className={cn(
                    'flex min-w-0 flex-col gap-2 rounded-lg border border-l-2 border-line-2 bg-card-2 px-3 py-2.5 transition-colors hover:bg-card',
                    !nodesProbed || pending || (dual && tone === 'idle')
                      ? 'border-l-line'
                      : dual
                        ? tone === 'ok'
                          ? 'border-l-green'
                          : tone === 'warn'
                            ? 'border-l-amber'
                            : 'border-l-destructive'
                        : n.probe === 'flaky'
                          ? 'border-l-amber'
                          : n.ok
                            ? 'border-l-green'
                            : 'border-l-destructive',
                  )}
                >
                  <div className="flex min-w-0 items-center gap-2">
                    <Dot tone={probeDotTone(n, nodesProbed, nodesProbing, testing, pilot)} />
                    <span
                      className={cn(
                        'min-w-0 flex-1 truncate text-[13px]',
                        nodesProbed && n.ok ? 'font-medium text-foreground' : 'text-fg-2',
                      )}
                      title={n.name}
                    >
                      {n.name}
                    </span>
                    <Badge plain className="max-w-[116px] truncate font-mono">{n.protocol ?? n.transport} · {n.subscribed ? '订阅' : '手动'}</Badge>
                  </div>
                  {dual && (
                    <div className="flex items-center justify-between gap-2 border-t border-line-2 pt-2">
                      <NodeLatencyPair node={n} />
                      {(testing || n.measuring) && <RefreshCw className="size-3 shrink-0 animate-spin text-faint" />}
                    </div>
                  )}
                  <div className={cn('flex min-h-[26px] items-center justify-between gap-2', !dual && 'border-t border-line-2 pt-2')}>
                    <span className={cn('inline-flex min-w-0 items-center gap-1.5 truncate text-[11.5px]', status.tone)}>
                      {status.label}
                    </span>
                    <span className="flex shrink-0 items-center gap-1">
                      {!dual && n.supported !== false && <CardReadout node={n} nodesProbed={nodesProbed} probing={nodesProbing} testing={testing} />}
                      {selection(n)}
                      {pilot && (
                        <Button
                          variant="ghost"
                          size="icon-sm"
                          disabled={testDisabled}
                          onClick={() => void probeNode(n.name)}
                          title="测试此节点（Ping / URLTest）"
                          aria-label={`测试节点 ${n.name}`}
                        >
                          <RefreshCw className={cn('size-3.5', (testing || n.measuring) && 'animate-spin')} />
                        </Button>
                      )}
                      {localConfig && (
                        <Button
                          variant="ghost"
                          size="icon-sm"
                          disabled={busy}
                          className="text-muted-foreground hover:text-destructive"
                          onClick={() => setRemoveTarget(n)}
                          title={`删除节点 ${n.name}`}
                          aria-label={`删除节点 ${n.name}`}
                        >
                          <Trash2 className="size-3.5" />
                        </Button>
                      )}
                    </span>
                  </div>
                </div>
              )
            })}
          </div>
        )}

        <ListFoot>
          {pilot
            ? 'Ping 为 ICMP 延迟，URLTest 为经节点访问 gstatic 204 的 HTTPS 延迟；延迟由后台静默探测定时刷新，切换节点不会触发测试。'
            : online
              ? '延迟来自内核批量握手探测。'
              : '内核离线时显示本地 yamabiko.toml 中的节点与订阅；启动内核后自动进行握手探测。'}
        </ListFoot>
      </ListCard>

      <Dialog open={dialog} onOpenChange={(v) => { if (!busy) setDialog(v) }}>
        <DialogContent>
          <DialogHeader>
            <DialogTitle>{provider?.configured ? '替换订阅' : '添加订阅'}</DialogTitle>
            <DialogDescription>将替换当前订阅来源，原配置无法找回。客户端不会回显你输入的地址。</DialogDescription>
          </DialogHeader>
          <DialogBody>
            <form
              onSubmit={(e) => {
                e.preventDefault()
                void submit()
              }}
            >
              <Input
                type="password"
                value={url}
                onChange={(e) => setUrl(e.target.value)}
                placeholder="https://…"
                autoComplete="off"
                className="font-mono text-xs"
                autoFocus
              />
              {error && <p className="mt-1.5 text-[11.5px] text-destructive">{error}</p>}
            </form>
          </DialogBody>
          <DialogFooter>
            <Button variant="secondary" disabled={busy} onClick={() => setDialog(false)}>取消</Button>
            <Button variant="default" disabled={busy} onClick={() => void submit()}>
              {provider?.configured ? '确认替换' : '确认添加'}
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>

      <Dialog open={nodeDialog} onOpenChange={(v) => { if (!busy) setNodeDialog(v) }}>
        <DialogContent className="w-[min(520px,calc(100vw-32px))]">
          <DialogHeader>
            <DialogTitle>添加节点</DialogTitle>
            <DialogDescription>
              每行粘贴一条节点链接。重复链接会跳过，多协议出站需要兼容的 TsuLab。
              {setupRequired ? '保存后会自动请求启动内核。' : '保存后自动请求内核加载。'}
            </DialogDescription>
          </DialogHeader>
          <DialogBody>
            <Textarea
              aria-label="节点链接，每行一条"
              rows={6}
              value={nodeUri}
              onChange={(e) => setNodeUri(e.target.value)}
              placeholder="tsubasa://密码@服务器:端口#节点名"
              className="min-h-[132px] font-mono text-xs"
              spellCheck={false}
              autoComplete="off"
              autoFocus
            />
            {nodeError && <p role="alert" className="mt-1.5 text-[11.5px] text-destructive">{nodeError}</p>}
          </DialogBody>
          <DialogFooter>
            <Button variant="secondary" disabled={busy} onClick={() => setNodeDialog(false)}>取消</Button>
            <Button variant="default" disabled={busy} onClick={() => void submitNode()}>确认导入</Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>

      <ConfirmDialog
        open={removeSubOpen}
        onOpenChange={setRemoveSubOpen}
        title="删除当前订阅"
        description={`将移除订阅地址及其下发的 ${provider?.nodes ?? 0} 个订阅节点，手动添加的节点会保留。删除后如需使用请重新添加订阅。`}
        confirmLabel="确认删除"
        danger
        onConfirm={confirmRemoveSub}
      />

      <ConfirmDialog
        open={removeTarget !== null}
        onOpenChange={(v) => { if (!v) setRemoveTarget(null) }}
        title="删除节点"
        description={removeTarget ? `确定删除「${removeTarget.name}」吗？${removeTarget.subscribed ? '该节点来自订阅，下次更新订阅时可能重新出现。' : '手动节点删除后无法找回。'}` : undefined}
        confirmLabel="确认删除"
        danger
        onConfirm={confirmRemoveNode}
      />
    </div>
  )
}