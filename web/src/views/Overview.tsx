import { useEffect, useMemo, useState, type ReactNode } from 'react'
import { Activity, ArrowDownUp, Gauge, Network, Route as RouteIcon, Satellite } from 'lucide-react'
import { NodePicker, PreviewDialog, Rtt } from '@/components/dialogs'
import { Dot, PageHead, PillSelect } from '@/components/chrome'
import { TrafficChart } from '@/components/traffic-chart'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { ListCard, ListFoot, ListHead, SectionLabel } from '@/components/ui/card'
import { Segmented } from '@/components/ui/segmented'
import { Skeleton } from '@/components/ui/skeleton'
import { Switch } from '@/components/ui/switch'
import { api, bytes, bytesShort, notify, useStore } from '@/lib/store'
import { sortLanesByGroupOrder } from '@/lib/group-order'
import { STRATEGY_DESC, STRATEGY_LABEL } from '@/lib/strategy'
import { cn } from '@/lib/utils'
import type { LocateTarget } from '@/views/Rules'

const STRATEGY_TABS = [
  { value: 'manual', label: '手动', title: '手动选择' },
  { value: 'auto', label: '自动', title: '自动选择' },
  { value: 'failover', label: '故障', title: '故障转移' },
] as const

const MODE_HINT: Record<string, string> = {
  off: '关闭网关接管与国内直连，仅本机代理',
  rule: '国内 IPv4 直连，其余流量走规则分流',
  global: '全部流量走代理，保留显式规则',
}

function Stat({ icon, label, value, hint }: { icon: ReactNode; label: ReactNode; value: ReactNode; hint?: ReactNode }) {
  return (
    <div className="min-w-0 bg-card px-3.5 py-3">
      <div className="flex items-center gap-1.5 truncate text-[11.5px] text-muted-foreground">
        <span className="text-faint">{icon}</span>
        {label}
      </div>
      <div className="mt-1 flex min-h-7 min-w-0 items-baseline gap-1.5">{value}</div>
      {hint != null && <div className="mt-0.5 truncate text-[11.5px] text-muted-foreground">{hint}</div>}
    </div>
  )
}

export function Overview({ onLocateRule }: { onLocateRule: (target?: LocateTarget) => void }) {
  const { status, fields, nodes, busy, runBusy, refresh, savedEdits, acceptSavedEdits, restartNeedsAdmin, rates, rateHistory, lastUpdated, nodesProbing, probeNodes, gatewayMode, gatewayTools, events, logs, errors } = useStore()
  const { pilot } = useStore()
  const [picker, setPicker] = useState<string | null | false>(false)
  const [preview, setPreview] = useState(false)
  const [applying, setApplying] = useState<Partial<Record<'gateway_enabled' | 'china_direct', boolean>>>({})

  // 排序与规则页一致：按 route.rules 中各分组首次出现的顺序。
  const lanes = useMemo(() => sortLanesByGroupOrder(status?.lanes ?? [], fields), [status?.lanes, fields])
  // 上次见到的分流组行数：骨架按它铺行，数据到达后高度不跳。
  const [skeletonRows] = useState(() => {
    try {
      const n = Number(localStorage.getItem('tsu.laneCount'))
      return Number.isInteger(n) && n >= 1 && n <= 40 ? n : 11
    } catch {
      return 11
    }
  })
  useEffect(() => {
    if (!status || !lanes.length) return
    try {
      localStorage.setItem('tsu.laneCount', String(lanes.length))
    } catch {
      /* ignore */
    }
  }, [status, lanes.length])

  const measured = useMemo(() => new Map(nodes.map((n) => [n.name, n.rtt_ms])), [nodes])
  const totalConns = lanes.reduce((a, l) => a + l.connections, 0)
  const recentRecords = gatewayTools
    ? events.slice(-4).reverse().map(({ time, text }) => ({ label: time, text, tone: 'muted' as const }))
    : logs.slice(-4).reverse().map(({ level, text }) => ({
        label: level.toUpperCase(),
        text,
        tone: level === 'warn' ? ('amber' as const) : level === 'error' ? ('red' as const) : ('muted' as const),
      }))

  const gatewayEnabled = applying.gateway_enabled ?? Boolean(savedEdits.gateway_enabled ?? fields?.gateway_enabled)
  const chinaDirect = applying.china_direct ?? Boolean(savedEdits.china_direct ?? fields?.china_direct)
  const enabledMode = chinaDirect ? 'rule' : 'global'
  const mode = gatewayEnabled ? enabledMode : 'off'

  const applyChange = async (label: string, changes: typeof applying, save: () => ReturnType<typeof api.setMode>) => {
    if (!fields || busy) return
    setApplying(changes)
    try {
      const result = await runBusy(save)
      if (!result.ok) return notify('操作失败', result.error, 'error')
      acceptSavedEdits(Object.entries(changes).map(([field, value]) => ({ field, value })))
      void refresh(['fields', 'status'])
      if (!result.applyError) notify(result.applying ? `${label}已保存，等待重新加载` : `${label}已生效`, undefined, 'success')
    } catch (error) {
      notify('操作失败', error instanceof Error ? error.message : undefined, 'error')
    } finally {
      setApplying({})
    }
  }

  const toggle = (field: 'gateway_enabled' | 'china_direct', label: string, value: boolean) =>
    applyChange(label, { [field]: value }, () => api.saveField('toggle', field, value))

  const setMode = (next: string) => {
    if (next === mode || (next !== 'off' && next !== 'rule' && next !== 'global')) return
    return applyChange('接管模式', { gateway_enabled: next !== 'off', china_direct: next === 'rule' }, () => api.setMode(next))
  }

  const setStrategy = async (lane: string, next: string) => {
    try {
      const r = await runBusy(() => api.setStrategy(lane, next))
      if (!r.ok) return notify('操作失败', r.error, 'error')
      notify(`${api.groupLabel(lane)} 策略已改为「${STRATEGY_LABEL[next]}」`, STRATEGY_DESC[next], 'success', 3600)
      await refresh(['fields', 'status'])
    } catch (e) {
      notify('操作失败', e instanceof Error ? e.message : undefined, 'error')
    }
  }

  const peakDown = rateHistory.length ? Math.max(...rateHistory.map((r) => r.down)) : 0
  const rtt = status?.stats.rtt_ms ?? null

  if (pilot) return (
    <div className="animate-page-in mx-auto flex w-full max-w-[1160px] flex-col gap-3">
      <PageHead hint={status ? `TsuLab · ${status.version ?? '—'} · ${fields?.socks_listen ?? '回环代理'}` : 'TsuLab · 离线'}
        actions={<Button size="sm" disabled={busy || !status} onClick={() => setPicker(null)}>选择节点</Button>} />
      <ListCard>
        <div className="grid grid-cols-2 gap-px bg-line-2 md:grid-cols-4">
          <Stat icon={<Network size={14} />} label="当前出口" value={status?.active || '—'} />
          <Stat icon={<Activity size={14} />} label="活动连接" value={status?.stats.active_connections ?? '—'}
            hint={status?.stats.total_connections == null ? undefined : `累计 ${status.stats.total_connections}`} />
          <Stat icon={<ArrowDownUp size={14} />} label="累计下载" value={status ? bytesShort(status.stats.bytes_down) : '—'} />
          <Stat icon={<ArrowDownUp size={14} />} label="累计上传" value={status ? bytesShort(status.stats.bytes_up) : '—'} />
        </div>
      </ListCard>
      <NodePicker open={picker === null && Boolean(status)} onOpenChange={(open) => { if (!open) setPicker(false) }}
        lane={null} laneName="默认出口" onSwitched={() => void refresh(['status'])} />
    </div>
  )

  return (
    <div className="animate-page-in mx-auto flex w-full max-w-[1160px] flex-col gap-3">
      <PageHead
        hint="出口与分流组实时状态 · 切换已运行分组的节点即时生效"
        actions={
          <>
            <Button variant="outline" size="sm" disabled={nodesProbing} onClick={() => void probeNodes()}>
              <Satellite className="size-3.5" /> {nodesProbing ? '探测中…' : '探测节点'}
            </Button>
            <Button variant="outline" size="sm" onClick={() => setPreview(true)}>
              <RouteIcon className="size-3.5" /> 分流预览
            </Button>
          </>
        }
      />

      <ListCard>
        <div className="grid grid-cols-2 gap-px bg-line-2 md:grid-cols-4">
          <Stat
            icon={<Network size={14} />}
            label="活动出口 · 漏网之鱼"
            value={
              <>
                <Dot tone={status?.waiting ? 'warn' : status ? 'ok' : 'idle'} />
                <span className="truncate text-[17px] font-semibold leading-7 tracking-[-.015em]">{status?.waiting?.name || status?.active || '—'}</span>
              </>
            }
            hint={status?.waiting ? status.waiting.problem || '正在建立首条会话' : '未匹配规则的连接走这里'}
          />
          <Stat
            icon={<Activity size={14} />}
            label="活动连接"
            value={<span className="font-mono text-[21px] font-semibold leading-7 tracking-[-.02em]">{totalConns}</span>}
            hint={`${lanes.length} 个分流组`}
          />
          <Stat
            icon={<ArrowDownUp size={14} />}
            label="累计流量"
            value={<span className="font-mono text-[21px] font-semibold leading-7 tracking-[-.02em]">{status ? bytesShort(status.stats.bytes_down) : '—'}</span>}
            hint={<span className="font-mono">↑ {status ? bytesShort(status.stats.bytes_up) : '—'}</span>}
          />
          <Stat
            icon={<Gauge size={14} />}
            label="内核 RTT"
            value={
              <>
                <span className={cn('font-mono text-[21px] font-semibold leading-7 tracking-[-.02em]', rtt == null ? 'text-faint' : rtt < 300 ? 'text-green' : rtt < 800 ? 'text-amber' : 'text-destructive')}>
                  {status?.stats.rtt_ms ?? '—'}
                </span>
                <span className="text-[11px] text-muted-foreground">ms</span>
              </>
            }
            hint="来自 /status 握手"
          />
        </div>
      </ListCard>

      <ListCard>
            <ListHead>
              分流组
              <span className="text-[11.5px] font-normal text-muted-foreground">{lanes.length} 个出口</span>
              <span className="ml-auto hidden text-[11px] font-normal text-muted-foreground md:inline">点组名管理规则 · 点出口切换节点</span>
            </ListHead>

            {status === null && lanes.length === 0 ? (
              <div aria-hidden="true">
                {Array.from({ length: skeletonRows }, (_, i) => (
                  <div key={i} className="flex min-h-[50px] items-center gap-2.5 border-line-2 px-3.5 py-2 not-first:border-t">
                    <div className="min-w-0 flex-1">
                      <Skeleton className="h-3 w-24" />
                      <Skeleton className="mt-2 h-2.5 w-36" />
                    </div>
                    <Skeleton className="h-[30px] w-36 rounded-lg" />
                  </div>
                ))}
              </div>
            ) : lanes.length === 0 ? (
              <div className="px-4 py-9 text-center text-[12.5px] text-muted-foreground">
                <b className="mb-1 block text-[13px] font-medium text-foreground">暂无分流组</b>请先在规则页新建分组
              </div>
            ) : (
              lanes.map((lane) => {
                const strategy = api.getStrategy(lane.name)
                const nodeMeasured = measured.get(lane.exit)
                const delay = lane.starting ? (
                  <span className="inline-flex items-center gap-1.5 text-xs text-amber"><Dot tone="warn" className="animate-pulse-dot" /> 握手中</span>
                ) : lane.rtt_ms != null ? (
                  <Rtt ms={lane.rtt_ms} />
                ) : nodeMeasured != null ? (
                  <Rtt ms={nodeMeasured} measured />
                ) : (
                  <Rtt ms={null} />
                )
                const tone = lane.starting ? 'warn' : lane.closed ? 'err' : 'ok'
                const stateText = lane.starting ? '连接中' : lane.closed ? '不可用' : '在线'
                return (
                  <div key={lane.name} className="flex min-h-[50px] items-center gap-2.5 border-line-2 px-2.5 py-2 pl-3.5 transition-colors not-first:border-t hover:bg-card-2">
                    <button
                      type="button"
                      onClick={() => onLocateRule({ group: lane.name })}
                      title="管理该组规则与域名"
                      className="flex min-w-0 flex-1 items-center gap-2.5 rounded-lg text-left outline-none focus-visible:ring-2 focus-visible:ring-ring/50"
                    >
                      <Dot tone={tone} />
                      <span className="min-w-0 flex-1">
                        <span className="flex min-w-0 items-center gap-1.5">
                          <span className="truncate font-medium">{api.groupLabel(lane.name)}</span>
                        </span>
                        <span className="mt-0.5 flex items-center gap-1.5 truncate text-[11.5px] text-muted-foreground">
                          <span className={tone === 'warn' ? 'text-amber' : tone === 'err' ? 'text-destructive' : undefined}>{stateText}</span>
                          <span className="text-faint">·</span>
                          <span>{lane.connections} 连接</span>
                          {gatewayTools && <><span className="text-faint">·</span><span>{STRATEGY_LABEL[strategy] ?? strategy}</span></>}
                        </span>
                      </span>
                    </button>
                    <div className="flex flex-none items-center gap-2">
                      {gatewayTools && (
                        <div className="hidden sm:block" title={`${STRATEGY_LABEL[strategy] ?? strategy}：${STRATEGY_DESC[strategy] ?? ''}`}>
                          <Segmented
                            size="sm"
                            ariaLabel={`${api.groupLabel(lane.name)} 选点策略`}
                            value={strategy}
                            options={STRATEGY_TABS}
                            onChange={(v) => {
                              if (v !== strategy) void setStrategy(lane.name, v)
                            }}
                          />
                        </div>
                      )}
                      <PillSelect
                        name={lane.exit}
                        tone={tone}
                        onClick={() => setPicker(lane.name)}
                        title={`切换出口节点：${lane.exit}`}
                        className="w-[190px] max-sm:w-[116px]"
                      />
                      <span className="hidden w-[70px] justify-end text-right sm:flex">{delay}</span>
                    </div>
                  </div>
                )
              })
            )}

            <ListFoot>
              <div className="flex w-full flex-wrap gap-x-4 gap-y-1">
                <span><b className="font-medium text-fg-2">手动选择</b> 固定出口，不自动切换</span>
                <span><b className="font-medium text-fg-2">自动选择</b> 连续两次探测都更快（快 30ms 且 20% 以上）才切换</span>
                <span><b className="font-medium text-fg-2">故障转移</b> 首选失效时切最快可用节点，恢复后切回</span>
              </div>
              <span className="flex-1 text-[11px] text-faint">延迟优先显示内核握手 RTT，标「测」的为 3 次节点握手探测取最优结果</span>
              <span className="font-mono text-[11px]">{lastUpdated ? `更新于 ${lastUpdated}` : ''}</span>
            </ListFoot>
          </ListCard>

      <ListCard>
            <ListHead>
              实时流量
              <span className="ml-auto flex items-center gap-1.5 font-normal">
                <Badge plain className="bg-primary-soft font-mono text-primary">↓ {bytes(rates.down)}/s</Badge>
                <Badge plain className="bg-green-soft font-mono text-green">↑ {bytes(rates.up)}/s</Badge>
              </span>
            </ListHead>
            <div className="relative px-2.5 pb-1 pt-2.5">
              <TrafficChart data={rateHistory} height={132} />
              {!rateHistory.length && (
                <span className="absolute inset-0 grid place-items-center pb-2 text-xs text-muted-foreground">{status ? '正在采集流量…' : '等待内核在线'}</span>
              )}
            </div>
            <div className="flex items-center justify-between px-3.5 pb-2.5 pt-1 text-[11.5px] text-muted-foreground">
              <span>{rateHistory.length > 0 ? `近 ${rateHistory.length} 次采样` : '等待采样'}</span>
              <span className="font-mono">峰值 ↓ <span className="text-fg-2">{bytesShort(peakDown)}/s</span></span>
            </div>
          </ListCard>

      <ListCard>
        <ListHead>
          接管与分流
          <span className="ml-auto text-[11.5px] font-normal text-muted-foreground">{fields ? (restartNeedsAdmin ? '重新加载需管理员授权' : '保存后自动应用') : '读取中…'}</span>
        </ListHead>
        {gatewayMode && (
          <>
            <div className="flex flex-wrap items-center gap-x-3 gap-y-2 border-b border-line-2 px-3.5 py-2.5">
              <div className="min-w-0 flex-1 basis-[240px]">
                <div className="text-[12.5px] font-medium text-fg-2">接管模式</div>
                <div className="mt-0.5 text-[11.5px] leading-relaxed text-muted-foreground">{fields ? MODE_HINT[mode] : '读取中…'}</div>
              </div>
              <div className="max-w-full flex-none">
                <Segmented
                  ariaLabel="接管模式"
                  size="sm"
                  value={mode}
                  options={[
                    { value: 'off', label: '直连' },
                    { value: 'rule', label: '规则' },
                    { value: 'global', label: '全局' },
                  ]}
                  onChange={(v) => void setMode(v)}
                />
              </div>
            </div>
            <div className="flex flex-wrap items-center gap-x-3 gap-y-2 border-b border-line-2 px-3.5 py-2.5">
              <div className="min-w-0 flex-1 basis-[240px]">
                <div className="text-[12.5px] font-medium text-fg-2">局域网网关</div>
                <div className="mt-0.5 text-[11.5px] text-muted-foreground">允许选定设备使用此主机的分流</div>
              </div>
              <Switch
                aria-label="局域网网关"
                checked={gatewayEnabled}
                disabled={busy || !fields}
                onCheckedChange={(v) => void toggle('gateway_enabled', '局域网网关', v)}
              />
            </div>
          </>
        )}
        <div className="flex flex-wrap items-center gap-x-3 gap-y-2 border-b border-line-2 px-3.5 py-2.5">
          <div className="min-w-0 flex-1 basis-[240px]">
            <div className="text-[12.5px] font-medium text-fg-2">国内直连</div>
            <div className="mt-0.5 text-[11.5px] text-muted-foreground">中国大陆 IPv4 网段直连</div>
          </div>
          <Switch
            aria-label="国内直连"
            checked={chinaDirect}
            disabled={busy || !fields}
            onCheckedChange={(v) => void toggle('china_direct', '国内直连', v)}
          />
        </div>
        <div className="flex flex-wrap items-center gap-x-3 gap-y-2 px-3.5 py-2.5">
          <div className="min-w-0 flex-1 basis-[240px]">
            <div className="text-[12.5px] font-medium text-fg-2">漏网之鱼 · 默认出口</div>
            <div className="mt-0.5 text-[11.5px] leading-relaxed text-muted-foreground">
              未匹配其他规则的连接走默认出口，已分组出口保持独立。
              {fields && <> 已保存 <span className="font-mono text-fg-2">{fields.active}</span>。</>}
            </div>
          </div>
          <PillSelect
            name={status?.waiting?.name || status?.active}
            tone={status?.waiting ? 'warn' : status ? 'ok' : 'idle'}
            onClick={() => setPicker(null)}
            title="切换默认出口节点"
            placeholder="—"
            className="w-[200px] max-w-full"
          />
        </div>
      </ListCard>

      <div>
        <SectionLabel>{gatewayTools ? '网关事件' : '内核日志'} <span className="font-normal normal-case tracking-normal text-faint">最近记录</span></SectionLabel>
        <ListCard>
          {recentRecords.length ? (
            recentRecords.map(({ label, text, tone }, index) => (
              <div key={index} className="flex min-h-[32px] items-baseline gap-2 border-line-2 px-3.5 py-1.5 text-xs not-first:border-t">
                <Badge plain variant={tone === 'amber' ? 'amber' : tone === 'red' ? 'red' : 'muted'} className="w-[58px] justify-center self-center font-mono text-[10px]">
                  {label}
                </Badge>
                <span className="min-w-0 flex-1 overflow-hidden text-ellipsis whitespace-nowrap text-fg-2" title={text}>{text}</span>
              </div>
            ))
          ) : (
            <p className="px-3.5 py-3 text-xs text-muted-foreground">{gatewayTools ? '暂无网关事件' : errors.logs ?? '暂无内核日志'}</p>
          )}
        </ListCard>
      </div>

      <NodePicker
        open={picker !== false}
        onOpenChange={(v) => !v && setPicker(false)}
        lane={picker === false ? null : picker}
        laneName={picker ? api.groupLabel(picker) : '漏网之鱼'}
        onSwitched={() => void refresh(['status', 'fields'])}
      />
      <PreviewDialog open={preview} onOpenChange={setPreview} initial="" onLocate={onLocateRule} />
    </div>
  )
}