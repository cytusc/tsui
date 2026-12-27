import { useEffect, useState } from 'react'
import { ConfirmDialog } from '@/components/dialogs'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { ListCard, ListFoot, ListHead } from '@/components/ui/card'
import { request } from '@/lib/api'

const channels = ['official', 'custom'] as const
type Channel = typeof channels[number]
const labels = { official: '官方稳定版', custom: '自编译性能版' }
const sources = { official: 'AFK-in-RL/yamabiko', custom: 'cytusc/yamabiko' }
type Runtime = { channel: Channel; version: string; managed: boolean; busy: boolean; os: string; arch: string }
type Target = { channel: Channel; version: string; hash: string; from: string }
const read = (signal?: AbortSignal) => request<Runtime>('kernel', undefined, signal)
const normalize = (version: string) => version.replace(/^v/, '')

export function KernelManager({ disabled }: { disabled: boolean }) {
  const [runtime, setRuntime] = useState<Runtime>()
  const [checking, setChecking] = useState<Channel>()
  const [target, setTarget] = useState<Target>()
  const [message, setMessage] = useState('')
  useEffect(() => {
    const controller = new AbortController()
    read(controller.signal).then(setRuntime).catch(() => {
      if (!controller.signal.aborted) setMessage('无法读取内核，请确认已连接并刷新页面。')
    })
    return () => controller.abort()
  }, [])

  async function check(channel: Channel) {
    setChecking(channel)
    setMessage('')
    try {
      const current = await read()
      setRuntime(current)
      setMessage(current.channel === channel
        ? '正在检查更新，发现新版后将自动下载并校验。'
        : '正在下载并校验内核，当前连接不受影响。')
      const downloaded = await request<Omit<Target, 'channel'>>('kernel/download', { channel })
      if (downloaded.from !== current.version) throw new Error('运行版本已变化，请刷新后重试。')
      setMessage('')
      setTarget({ ...downloaded, channel })
    } catch (error) {
      setMessage(error instanceof Error ? error.message : '内核下载失败，请重试。')
    } finally {
      setChecking(undefined)
    }
  }

  async function install() {
    if (!target || disabled) return false
    try {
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
      const current = await read()
      setRuntime(current)
      setMessage(normalize(current.version) === normalize(target.version)
        ? '新内核已通过运行检查。' : '切换未确认，请核对运行版本和网关日志。')
    } catch (error) {
      setMessage(error instanceof Error ? error.message : '切换连接中断，请刷新核对运行状态。')
    } finally {
      setTarget(undefined)
    }
    return true
  }

  return (
    <ListCard>
      <ListHead>内核管理
        {runtime && <span className="ml-auto font-mono text-[11.5px] font-normal text-muted-foreground">{runtime.os} · {runtime.arch}</span>}
      </ListHead>
      {channels.map(channel => {
        const active = runtime?.channel === channel
        return (
          <div key={channel} className="flex flex-wrap items-center gap-2 border-b border-line-2 px-3.5 py-2.5">
            <div className="min-w-0 flex-1 basis-[180px]">
              <div className="flex flex-wrap items-center gap-2 text-[12.5px] font-medium text-fg-2">
                {labels[channel]}
                {channel === 'official' && <Badge plain variant="muted">默认</Badge>}
                {active && <Badge plain variant="green">运行中 · {runtime.version}</Badge>}
              </div>
              <div className="mt-0.5 text-[11.5px] text-muted-foreground">{sources[channel]}</div>
            </div>
            <Button size="sm" variant={active ? 'outline' : 'default'} disabled={disabled || !runtime?.managed || !!checking || !!target}
              onClick={() => void check(channel)}>
              {checking === channel ? (active ? '检查并下载…' : '下载校验中…') : (active ? '检查更新' : '下载安装')}
            </Button>
          </div>
        )
      })}
      <ListFoot><span role="status">{message || (runtime && !runtime.managed
        ? '当前为外部内核，请通过托盘或受管网关切换。' : '切换保留配置和分流，健康检查失败时恢复原内核。')}</span></ListFoot>
      <ConfirmDialog open={!!target} onOpenChange={open => { if (!open) setTarget(undefined) }}
        title="确认更换内核" confirmLabel="开始切换内核" onConfirm={install}
        description="下载和校验已完成。切换时连接会短暂中断，配置和分流将保留。">
        {target && runtime && (
          <div className="space-y-3">
            <div className="grid gap-2 sm:grid-cols-2">
              <div className="rounded-xl border border-line-2 bg-secondary p-3">
                <div className="text-xs text-muted-foreground">当前运行</div>
                <div className="mt-2 text-sm font-semibold">{labels[runtime.channel]}</div>
                <div className="mt-1 break-all font-mono text-xs">v{normalize(runtime.version)}</div>
              </div>
              <div className="rounded-xl border border-primary/30 bg-primary-soft p-3">
                <div className="text-xs font-medium text-primary">即将切换 · 已校验</div>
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
