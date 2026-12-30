import { useEffect, useState } from 'react'
import { ConfirmDialog } from '@/components/dialogs'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { ListCard, ListFoot, ListHead } from '@/components/ui/card'
import { request } from '@/lib/api'
import { useStore } from '@/lib/store'

const channels = ['official', 'custom'] as const
type Channel = typeof channels[number]
const labels = { official: '官方稳定版', custom: '自编译性能版' }
const sources = { official: 'AFK-in-RL/yamabiko', custom: 'cytusc/yamabiko' }
type LocalKernel = { version: string; hash: string }
type Runtime = {
  channel: Channel | null
  selected?: Channel | 'tsu-lab' | null
  running?: Channel | 'tsu-lab' | null
  version: string
  managed: boolean
  busy: boolean
  os: string
  arch: string
  installed: Partial<Record<Channel, LocalKernel>>
  pilot?: { selected: boolean; running: boolean; installed: boolean; mode?: string; capabilities?: { udp_targets?: boolean }; blocked?: string; version?: string; running_version?: string; error?: string }
}
type Target = LocalKernel & { channel: Channel; from: string }
const read = (signal?: AbortSignal) => request<Runtime>('kernel', undefined, signal)
const normalize = (version: string) => version.replace(/^v/, '')

export function KernelManager({ disabled }: { disabled: boolean }) {
  const { status, pilot, duringKernelChange } = useStore()
  const [selection, setSelection] = useState<Channel | 'tsu-lab' | 'stop'>()
  const [selecting, setSelecting] = useState(false)
  const [runtime, setRuntime] = useState<Runtime>()
  const [checking, setChecking] = useState<Channel>()
  const [target, setTarget] = useState<Target>()
  const [message, setMessage] = useState('')
  const [preview, setPreview] = useState<{
    nodes: { name: string; protocol: string; subscribed: boolean; supported: boolean; reason?: string }[]
    provider: { configured: boolean; nodes: number; updated: string }
  }>()
  const [previewError, setPreviewError] = useState('')
  const pilotRuntime = runtime?.pilot
  const pilotUnavailable = !pilotRuntime || (!pilotRuntime.running && (!pilotRuntime.installed || !pilotRuntime.version || !!pilotRuntime.blocked))
  useEffect(() => {
    if (selecting) return
    const controller = new AbortController()
    read(controller.signal).then(current => {
      if (!controller.signal.aborted) setRuntime(current)
    }).catch(() => {
      if (controller.signal.aborted) return
      setRuntime(undefined)
      setSelection(undefined)
    })
    return () => controller.abort()
  }, [status?.runtime, pilot, selecting])

  async function select() {
    if (!selection || disabled || selecting || !runtime || runtime.busy) return false
    if ((selection === 'tsu-lab' || selection === 'stop') &&
      (pilotUnavailable || pilotRuntime?.running !== (selection === 'stop'))) return false
    setSelecting(true)
    try {
      await duringKernelChange(() => selection === 'stop'
        ? request('kernel/stop', {})
        : request('kernel/select', { channel: selection }))
      setMessage(selection === 'stop' ? 'TsuLab 已停止。' : '内核已就绪。')
    } catch (error) {
      setMessage(error instanceof Error ? error.message : '操作失败，请刷新运行状态。')
    } finally {
      await read().then(setRuntime).catch(() => setRuntime(undefined))
      setSelecting(false)
      setSelection(undefined)
    }
    return true
  }

  async function check(channel: Channel) {
    setChecking(channel)
    setMessage('')
    try {
      const current = await read().catch(error => {
        setRuntime(undefined)
        throw error
      })
      setRuntime(current)
      const saved = current.installed[channel]
      setMessage(current.channel === channel || saved
        ? '正在检查更新，发现新版后将自动下载并保存。'
        : '正在下载并校验内核，当前连接不受影响。')
      const downloaded = await request<Omit<Target, 'channel'>>('kernel/download', { channel })
      if (downloaded.from !== current.version) throw new Error('运行版本已变化，请刷新后重试。')
      setRuntime({ ...current, installed: { ...current.installed, [channel]: downloaded } })
      if (saved?.hash === downloaded.hash && saved.version === downloaded.version) {
        setMessage('本地内核已是最新版本。')
        return
      }
      setMessage('内核已保存到本地，取消后仍可随时切换。')
      setTarget({ ...downloaded, channel })
    } catch (error) {
      setMessage(error instanceof Error ? error.message : '内核下载失败，请重试。')
    } finally {
      setChecking(undefined)
    }
  }

  async function install() {
    if (!target || disabled || !runtime?.managed || runtime.busy) return false
    try {
      const current = await duringKernelChange(async () => {
        const result = await request<{ pending: boolean }>('kernel/confirm', target)
        if (result.pending) {
          setMessage('网关正在切换，等待路径健康检查…')
          for (let i = 0; i < 75; i++) {
            await new Promise(resolve => setTimeout(resolve, 2000))
            const current = await read(AbortSignal.timeout(2500)).catch(() => undefined)
            if (current && !current.busy && normalize(current.version) === normalize(target.version)) break
            if (i > 3 && current && !current.busy) break
          }
        }
        return read()
      })
      setRuntime(current)
      setMessage(normalize(current.version) === normalize(target.version)
        ? '新内核已通过运行检查。' : '切换未确认，请核对运行版本和网关日志。')
    } catch (error) {
      setMessage(error instanceof Error ? error.message : '切换连接中断，请刷新核对运行状态。')
      await read().then(setRuntime).catch(() => setRuntime(undefined))
    } finally {
      setTarget(undefined)
    }
    return true
  }

  const running = runtime?.running === undefined ? runtime?.channel : runtime.running
  const selected = runtime?.selected === undefined && !runtime?.pilot?.selected ? runtime?.channel : runtime?.selected
  return (
    <ListCard>
      <ListHead>内核管理
        {runtime && <span className="ml-auto font-mono text-[11.5px] font-normal text-muted-foreground">{runtime.os} · {runtime.arch}</span>}
      </ListHead>
      {channels.map(channel => {
        const active = running === channel
        const resident = runtime?.pilot?.selected && (runtime.channel === channel || runtime.channel === null)
        const saved = runtime?.installed[channel]
        const ready = saved && (!active || normalize(saved.version) !== normalize(runtime?.version ?? ''))
        const locked = disabled || !runtime?.managed || runtime.busy || !!checking || !!target || !!selection || selecting
        return (
          <div key={channel} className="flex flex-wrap items-center gap-2 border-b border-line-2 px-3.5 py-2.5">
            <div className="min-w-0 flex-1 basis-[180px]">
              <div className="flex flex-wrap items-center gap-2 text-[12.5px] font-medium text-fg-2">
                {labels[channel]}
                {channel === 'official' && <Badge plain variant="muted">默认</Badge>}
                {selected === channel && <Badge plain variant="accent">已选中</Badge>}
                {active && runtime && <Badge plain variant="green">运行中 · {runtime.version}</Badge>}
                {ready && <Badge plain variant="accent">已安装 · {saved.version}</Badge>}
              </div>
              <div className="mt-0.5 text-[11.5px] text-muted-foreground">{sources[channel]}</div>
            </div>
            <div className="flex flex-wrap items-center gap-2">
              <Button size="sm" variant={active || saved ? 'outline' : 'default'} disabled={locked}
                onClick={() => void check(channel)}>
                {checking === channel ? '正在处理…' : (active || saved ? '检查更新' : '下载安装')}
              </Button>
              {resident && (
                <Button size="sm" disabled={locked} onClick={() => setSelection(channel)}>切回此内核</Button>
              )}
              {ready && runtime && (!resident || normalize(saved.version) !== normalize(runtime.version)) && (
                <Button size="sm" disabled={locked}
                  onClick={() => setTarget({ ...saved, channel, from: runtime.version })}>
                  {active ? '应用更新' : '切换内核'}
                </Button>
              )}
            </div>
          </div>
        )
      })}
      <div className="flex flex-wrap items-center gap-2 border-b border-line-2 px-3.5 py-2.5">
        <div className="min-w-0 flex-1 basis-[180px]">
          <div className="flex flex-wrap items-center gap-2 text-[12.5px] font-medium text-fg-2">
            TsuLab（Rust）
            {pilotRuntime?.selected && <Badge plain variant="accent">已选中</Badge>}
            {pilotRuntime?.running && <Badge plain variant="green">运行中 · {pilotRuntime.running_version}</Badge>}
          </div>
          <div className="mt-0.5 text-[11.5px] text-muted-foreground">
            {pilotRuntime ? (pilotRuntime.installed ? `已侧载 ${pilotRuntime.version ?? ''}` : '将 tsu-lab.exe 放到 TSUI 同目录') : '状态未知'}
            {pilotRuntime?.mode && (pilotRuntime.mode === 'adapter' ? ' · 当前配置 TUN' : ' · 当前配置代理')}
            {' · TCP · '}{pilotRuntime?.running ? (pilotRuntime.capabilities?.udp_targets ? 'UDP 可用' : '当前节点不支持 UDP') : 'UDP 取决于节点'}
          </div>
          {pilotRuntime?.blocked && <p className="text-xs text-destructive">{pilotRuntime.blocked}</p>}
          {pilotRuntime && (
            <details className="mt-2 text-xs" onToggle={async event => {
              if (!event.currentTarget.open) return
              setPreview(undefined)
              setPreviewError('')
              try {
                setPreview(await request<NonNullable<typeof preview>>('kernel?preview=lab'))
              } catch {
                setPreviewError('无法读取本地节点和订阅信息')
              }
            }}>
              <summary className="cursor-pointer select-none text-[11.5px] font-medium text-primary hover:underline">
                查看节点、协议兼容性和订阅
              </summary>
              <div className="mt-2 rounded-lg border border-line-2 bg-card-2 p-2.5">
                {!preview ? (
                  <p className="text-[11.5px] text-muted-foreground">{previewError || '读取中…'}</p>
                ) : (
                  <>
                    <div className="mb-2 flex flex-wrap items-center gap-x-3 gap-y-1 border-b border-line-2 pb-1.5 text-[11.5px] text-muted-foreground">
                      <span>共 <b className="font-medium text-fg-2">{preview.nodes.length}</b> 个节点</span>
                      <Badge plain variant={preview.provider.configured ? 'green' : 'muted'}>
                        {preview.provider.configured ? '已配置订阅' : '未配置订阅'}
                      </Badge>
                      <span>订阅节点 {preview.provider.nodes}</span>
                      {preview.provider.updated && <span className="font-mono text-[11px]">{preview.provider.updated}</span>}
                    </div>
                    {preview.nodes.length === 0 ? (
                      <p className="py-1 text-[11.5px] text-muted-foreground">暂无节点</p>
                    ) : (
                      <ul className="max-h-52 divide-y divide-line-2 overflow-auto">
                        {preview.nodes.map((node, i) => (
                          <li key={i} className="flex flex-wrap items-center gap-1.5 py-1.5 text-[11.5px]">
                            <span className="min-w-0 flex-1 truncate font-medium text-fg-2" title={node.name}>{node.name}</span>
                            <Badge plain className="font-mono">{node.protocol}</Badge>
                            <Badge plain variant="muted">{node.subscribed ? '订阅' : '手动'}</Badge>
                            <Badge plain variant={node.supported ? 'green' : 'red'}>
                              {node.supported ? '兼容' : node.reason || '不兼容'}
                            </Badge>
                          </li>
                        ))}
                      </ul>
                    )}
                  </>
                )}
              </div>
            </details>
          )}
          {pilotRuntime?.error && <p className="text-xs text-destructive">{pilotRuntime.error}</p>}
        </div>
        <Button size="sm" disabled={disabled || runtime?.busy || selecting || !!checking || !!target || !!selection || pilotUnavailable}
          onClick={() => setSelection(pilotRuntime?.running ? 'stop' : 'tsu-lab')}>
          {pilotRuntime?.running ? '停止 TsuLab' : pilotRuntime?.selected ? '启动 TsuLab' : '切换至此内核'}
        </Button>
      </div>
      <ConfirmDialog open={!!selection} onOpenChange={open => { if (!open && !selecting) setSelection(undefined) }}
        title={selection === 'stop' ? '停止 TsuLab' : '确认更换或启动内核'}
        confirmLabel={selection === 'stop' ? '停止' : '继续'} onConfirm={select}
            description="操作可能短暂中断连接。切换前会检查运行模式和所选节点。" />
      <ListFoot><span role="status">{message || (!runtime ? '未获取内核状态，请确认已连接并刷新页面。' : !runtime.managed
        ? '当前为外部内核，请通过托盘或受管网关切换。' : '已安装的内核可离线切换，配置和分流保持不变。')}</span></ListFoot>
      <ConfirmDialog open={!!target} onOpenChange={open => { if (!open) setTarget(undefined) }}
        title="确认更换内核" confirmLabel="开始切换内核" onConfirm={install}
        description="将使用本地内核，无需重新下载。切换时连接会短暂中断。">
        {target && runtime && (
          <div className="space-y-3">
            <div className="grid gap-2 sm:grid-cols-2">
              <div className="rounded-xl border border-line-2 bg-secondary p-3">
                <div className="text-xs text-muted-foreground">当前运行</div>
                <div className="mt-2 text-sm font-semibold">{running === 'tsu-lab' ? 'TsuLab（Rust）' : running ? labels[running] : '离线'}</div>
                {running && <div className="mt-1 break-all font-mono text-xs">{running === 'tsu-lab' ? runtime.pilot?.running_version : `v${normalize(runtime.version)}`}</div>}
              </div>
              <div className="rounded-xl border border-primary/30 bg-primary-soft p-3">
                <div className="text-xs font-medium text-primary">即将切换 · 已安装</div>
                <div className="mt-2 text-sm font-semibold">{labels[target.channel]}</div>
                <div className="mt-1 break-all font-mono text-xs">v{normalize(target.version)}</div>
              </div>
            </div>
            <p className="text-xs text-muted-foreground">切换后自动检查连接，检查失败时恢复原内核。</p>
          </div>
        )}
      </ConfirmDialog>
    </ListCard>
  )
}
