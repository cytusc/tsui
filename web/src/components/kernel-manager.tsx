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
type Target = { channel: Channel; version: string }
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
      const release = await request<{ version: string }>('kernel/check', { channel })
      if (current.channel === channel && normalize(release.version) === normalize(current.version)) {
        setMessage('当前渠道已是最新版本。')
      } else {
        setTarget({ channel, version: release.version })
      }
    } catch (error) {
      setMessage(error instanceof Error ? error.message : '无法检查发行版本')
    } finally {
      setChecking(undefined)
    }
  }

  async function install() {
    if (!target || disabled) return false
    try {
      const result = await request<{ pending: boolean }>('kernel/install', target)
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
                {active && <Badge plain variant="green">运行中 · {runtime.version}</Badge>}
              </div>
              <div className="mt-0.5 text-[11.5px] text-muted-foreground">{sources[channel]}</div>
            </div>
            <Button size="sm" variant="outline" disabled={disabled || !runtime?.managed || !!checking || !!target}
              onClick={() => void check(channel)}>
              {checking === channel ? '正在检查…' : (active ? '检查更新' : '查看可切换版本')}
            </Button>
          </div>
        )
      })}
      <ListFoot><span role="status">{message || (runtime && !runtime.managed
        ? '当前为外部内核，请通过托盘或受管网关切换。' : '切换保留配置和分流，健康检查失败时恢复原内核。')}</span></ListFoot>
      <ConfirmDialog open={!!target} onOpenChange={open => { if (!open) setTarget(undefined) }}
        title="确认更换内核" confirmLabel="下载并切换" onConfirm={install}
        description={target && `从 ${sources[target.channel]} 下载 ${target.version}，替换当前 ${runtime?.version}。校验完成后连接会短暂中断，验证成功后清理旧版。`} />
    </ListCard>
  )
}
