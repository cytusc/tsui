import { useEffect, useMemo, useState, type ReactNode } from 'react'
import { LayoutGrid, List as ListIcon, Play, Plus, RefreshCw, Replace } from 'lucide-react'
import { Dot, PageHead } from '@/components/chrome'
import { Rtt, rttClass } from '@/components/dialogs'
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
import { Skeleton } from '@/components/ui/skeleton'
import { api, notify, useStore } from '@/lib/store'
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
const NODE_VIEW_KEY = 'tsu.provider.nodeView'
const NODE_PROBE_TTL_MS = 5 * 60_000

function readNodeView(): NodeView {
  try {
    return localStorage.getItem(NODE_VIEW_KEY) === 'card' ? 'card' : 'list'
  } catch {
    return 'list'
  }
}

type NodeProbingState = { round: number; total: number } | null

function probePending(node: NodeInfo, nodesProbed: boolean, probing: boolean, testing: NodeProbingState = null) {
  return Boolean(testing) || (probing && nodesProbed && !node.ok && node.probe !== 'flaky')
}

function probeDotTone(node: NodeInfo, nodesProbed: boolean, probing: boolean, testing: NodeProbingState = null): 'idle' | 'ok' | 'warn' | 'err' {
  if (!nodesProbed || probePending(node, nodesProbed, probing, testing)) return 'idle'
  if (node.probe === 'flaky') return 'warn'
  return node.ok ? 'ok' : 'err'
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

export function ProviderView() {
  const {
    provider,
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
    probedAtMs,
    restartNeedsAdmin,
  } = useStore()
  const [dialog, setDialog] = useState(false)
  const [url, setUrl] = useState('')
  const [error, setError] = useState('')
  const [nodeDialog, setNodeDialog] = useState(false)
  const [nodeUri, setNodeUri] = useState('')
  const [nodeError, setNodeError] = useState('')
  const [nodeView, setNodeView] = useState<NodeView>(readNodeView)

  const changeNodeView = (next: NodeView) => {
    setNodeView(next)
    try {
      localStorage.setItem(NODE_VIEW_KEY, next)
    } catch {
      /* ignore */
    }
  }

  useEffect(() => {
    if (!online) return
    if (!nodesProbed || Date.now() - probedAtMs > NODE_PROBE_TTL_MS) void probeNodes()
  }, [online, nodesProbed, probedAtMs, probeNodes, pilot])

  const stats = useMemo(() => {
    const ok = nodes.filter((n) => n.ok && n.rtt_ms != null)
    const flaky = nodes.filter((n) => !n.ok && n.probe === 'flaky').length
    const bad = nodes.length - ok.length - flaky
    const avg = ok.length ? Math.round(ok.reduce((a, n) => a + (n.rtt_ms ?? 0), 0) / ok.length) : null
    return { ok: ok.length, flaky, bad, avg }
  }, [nodes])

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
      await probeNodes(true)
    } catch (e) {
      notify('操作失败', e instanceof Error ? e.message : undefined, 'error')
    }
  }

  const update = async () => {
    try {
      const r = await runBusy(() => api.subscribe(''))
      notifyNodeSaved(r.nodes == null ? '已保存订阅' : `已保存 ${r.nodes} 个订阅节点`, r)
      await refresh(['provider'])
      await probeNodes(true)
    } catch (e) {
      notify('操作失败', e instanceof Error ? e.message : undefined, 'error')
    }
  }

  const submitNode = async () => {
    setNodeError('')
    if (!nodeUri.trim()) return setNodeError('请粘贴 tsubasa:// 节点链接，每行一条')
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
      await probeNodes(true)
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
        ? `正在测速：第 ${probeProgress.round}/${probeProgress.total} 轮（逐轮取最优）…`
        : nodesProbed
          ? '正在重新测速（3 次取最优）…'
          : '正在测速（3 次取最优）…'
      : probingNode
        ? `正在单独测试 ${probingNode.name}：第 ${probingNode.round}/${probingNode.total} 轮（逐轮取最优）…`
        : nodesProbed
          ? [
              `${stats.ok} 可用`,
              stats.flaky > 0 ? `${stats.flaky} 波动` : '',
              stats.bad > 0 ? `${stats.bad} 未测通` : '',
              `探测于 ${probedAt}`,
            ]
              .filter(Boolean)
              .join(' · ')
          : '进入页面自动探测，5 分钟内复用最近结果'
  const probingLabel = nodesProbing
    ? probeProgress
      ? `第 ${probeProgress.round}/${probeProgress.total} 轮…`
      : '测速中…'
    : online ? '重新探测' : '重新读取'

  return (
    <div className="animate-page-in mx-auto flex w-full max-w-[1160px] flex-col gap-3">
      <PageHead
        hint="管理订阅源和 tsubasa:// 节点，保存后自动加载"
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
            <Button variant="outline" size="sm" disabled={nodesProbing || !provider?.configured} onClick={() => void update()}>
              <RefreshCw className={cn('size-3.5', nodesProbing && 'animate-spin')} /> 立即更新
            </Button>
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
            <span className="truncate font-mono text-[14px] leading-7 text-fg-2">{provider?.updated ?? '—'}</span>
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
            <Button size="sm" variant="secondary" disabled={pilot || nodesProbing || probingNode !== null} onClick={() => void probeNodes()}>
              <RefreshCw className={cn('size-3.5', nodesProbing && 'animate-spin')} /> {probingLabel}
            </Button>
          </div>
        </ListHead>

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
                  <Button size="sm" disabled={pilot} onClick={() => void probeNodes()}>开始探测</Button>
                )}
              </div>
            </Empty>
          )
        ) : nodeView === 'list' ? (
          <div>
            <div className="hidden grid-cols-[minmax(0,1fr)_72px_160px_32px] items-center gap-3 border-b border-line-2 bg-card-2/60 px-3.5 py-1.5 text-[10.5px] font-medium tracking-[.04em] text-faint sm:grid">
              <span>节点</span>
              <span className="text-center">传输</span>
              <span className="text-right">延迟 / 状态</span>
              <span className="text-center">测试</span>
            </div>
            {nodes.map((n) => {
              const testing = probingNode?.name === n.name ? probingNode : null
              const testDisabled = pilot || !online || nodesProbing || probingNode !== null
              return (
                <div
                  key={n.name}
                  className="flex min-h-[44px] items-center gap-3 border-b border-line-2 px-3.5 py-2 text-[12.5px] transition-colors last:border-0 hover:bg-card-2"
                >
                  <span className="flex min-w-0 flex-1 items-center gap-2.5">
                    <Dot tone={probeDotTone(n, nodesProbed, nodesProbing, testing)} />
                    <span
                      className={cn('truncate', nodesProbed && n.ok ? 'font-medium text-foreground' : 'text-muted-foreground')}
                      title={n.name}
                    >
                      {n.name}
                    </span>
                  </span>
                  <Badge plain className="hidden w-[72px] shrink-0 justify-center font-mono sm:inline-flex">{n.transport}</Badge>
                  <span className="flex shrink-0 justify-end text-right sm:w-[160px]">
                    {pilot ? <span className="text-xs text-muted-foreground">{n.supported ? '兼容 · 未探测' : '试点暂不可用'}</span> : <ProbeReadout node={n} online={online} nodesProbed={nodesProbed} probing={nodesProbing} testing={testing} />}
                  </span>
                  <span className="flex w-8 shrink-0 justify-center">
                    <Button
                      variant="ghost"
                      size="icon-sm"
                      disabled={testDisabled}
                      onClick={() => void probeNode(n.name)}
                      title={testing ? `正在测试（第 ${testing.round}/${testing.total} 轮）` : '单独测试此节点（连续握手 3 次取最优）'}
                      aria-label={`测试节点 ${n.name}`}
                    >
                      <RefreshCw className={cn('size-3.5', testing && 'animate-spin')} />
                    </Button>
                  </span>
                </div>
              )
            })}
          </div>
        ) : (
          <div className="grid grid-cols-1 gap-2.5 p-3 sm:grid-cols-2 xl:grid-cols-3">
            {nodes.map((n) => {
              const testing = probingNode?.name === n.name ? probingNode : null
              const testDisabled = pilot || !online || nodesProbing || probingNode !== null
              const status = pilot ? { label: n.supported ? '兼容 · 未探测' : '试点暂不可用', tone: 'text-muted-foreground' } : cardStatus(n, online, nodesProbed, nodesProbing, testing)
              return (
                <div
                  key={n.name}
                  className={cn(
                    'flex min-w-0 flex-col gap-2.5 rounded-lg border border-l-2 border-line-2 bg-card-2 px-3 py-2.5 transition-colors hover:bg-card',
                    !nodesProbed || probePending(n, nodesProbed, nodesProbing)
                      ? 'border-l-line'
                      : n.probe === 'flaky'
                        ? 'border-l-amber'
                        : n.ok
                          ? 'border-l-green'
                          : 'border-l-destructive',
                  )}
                >
                  <div className="flex min-w-0 items-center gap-2">
                    <Dot tone={probeDotTone(n, nodesProbed, nodesProbing, testing)} />
                    <span
                      className={cn(
                        'min-w-0 flex-1 truncate text-[13px]',
                        nodesProbed && n.ok ? 'font-medium text-foreground' : 'text-fg-2',
                      )}
                      title={n.name}
                    >
                      {n.name}
                    </span>
                    <Badge plain className="font-mono">{n.transport}</Badge>
                  </div>
                  <div className="flex min-h-[22px] items-center justify-between gap-2 border-t border-line-2 pt-2">
                    <span className={cn('inline-flex items-center gap-1.5 text-[11.5px]', status.tone)}>
                      {status.label}
                    </span>
                    <span className="flex shrink-0 items-center gap-1">
                      <CardReadout node={n} nodesProbed={nodesProbed} probing={nodesProbing} testing={testing} />
                      <Button
                        variant="ghost"
                        size="icon-sm"
                        disabled={testDisabled}
                        onClick={() => void probeNode(n.name)}
                        title={testing ? `正在测试（第 ${testing.round}/${testing.total} 轮）` : '单独测试此节点（连续握手 3 次取最优）'}
                        aria-label={`测试节点 ${n.name}`}
                      >
                        <RefreshCw className={cn('size-3.5', testing && 'animate-spin')} />
                      </Button>
                    </span>
                  </div>
                </div>
              )
            })}
          </div>
        )}

        <ListFoot>
          {pilot ? 'TsuLab 可使用兼容的基础 Tsubasa 节点。TSUI 继续管理原始节点与订阅。' : online
            ? '延迟来自握手探测，每个节点连续测 3 次取最优；可点行尾按钮单独测试，或点右上角重新探测全部节点。本轮 3 次均未测通但近期可用过会标为波动并保留上次 RTT。'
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
              每行粘贴一条 tsubasa:// 节点链接。重复链接会跳过，节点名取链接末尾 #名称。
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
    </div>
  )
}