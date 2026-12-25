import { useState, type ReactNode } from 'react'
import {
  Activity,
  CloudDownload,
  GitBranch,
  Link2,
  Monitor,
  Moon,
  RefreshCw,
  ScrollText,
  SlidersHorizontal,
  Sun,
  Waypoints,
  WifiOff,
} from 'lucide-react'
import { PendingDialog } from '@/components/dialogs'
import { UpdateCapsule, UpdateDialog } from '@/components/update'
import { Button } from '@/components/ui/button'
import { api, bytes, notify, useStore } from '@/lib/store'
import { useTheme } from '@/lib/theme'
import { useUpdate } from '@/lib/update-store'
import { cn } from '@/lib/utils'

export type ViewId = 'overview' | 'flow' | 'connections' | 'logs' | 'rules' | 'provider' | 'settings'

/** 非首屏视图懒加载；悬停导航或空闲时预取，点开后无需等待加载与求值。 */
export function prefetchView(id: ViewId) {
  if (id === 'flow') void import('@/views/Flow')
  else if (id === 'connections') void import('@/views/Connections')
  else if (id === 'logs') void import('@/views/Logs')
  else if (id === 'rules') void import('@/views/Rules')
  else if (id === 'provider') void import('@/views/Provider')
  else if (id === 'settings') void import('@/views/Settings')
}

export const NAV: { id: ViewId; label: string; icon: ReactNode; key: string }[] = [
  { id: 'overview', label: '概览', icon: <Activity size={15} strokeWidth={1.9} />, key: '1' },
  { id: 'flow', label: '导流', icon: <Waypoints size={15} strokeWidth={1.9} />, key: '2' },
  { id: 'connections', label: '连接', icon: <Link2 size={15} strokeWidth={1.9} />, key: '3' },
  { id: 'logs', label: '日志', icon: <ScrollText size={15} strokeWidth={1.9} />, key: '4' },
  { id: 'rules', label: '规则', icon: <GitBranch size={15} strokeWidth={1.9} />, key: '5' },
  { id: 'provider', label: '订阅', icon: <CloudDownload size={15} strokeWidth={1.9} />, key: '6' },
  { id: 'settings', label: '设置', icon: <SlidersHorizontal size={15} strokeWidth={1.9} />, key: '7' },
]

export function Dot({ tone = 'idle', className }: { tone?: 'idle' | 'ok' | 'warn' | 'err' | 'acc'; className?: string }) {
  const color =
    tone === 'ok' ? 'bg-green' : tone === 'warn' ? 'bg-amber' : tone === 'err' ? 'bg-destructive' : tone === 'acc' ? 'bg-primary' : 'bg-faint'
  return <span aria-hidden="true" className={cn('inline-block size-1.5 flex-none rounded-full', color, className)} />
}

/** 出口选择胶囊：magpie 列表右侧模型选择器的形态。 */
export function PillSelect({
  name,
  tone = 'acc',
  onClick,
  disabled,
  title,
  placeholder = '选择出口',
  className,
}: {
  name?: string
  tone?: 'ok' | 'warn' | 'err' | 'acc' | 'idle'
  onClick: () => void
  disabled?: boolean
  title?: string
  placeholder?: string
  className?: string
}) {
  return (
    <button
      type="button"
      onClick={onClick}
      disabled={disabled}
      title={title ?? name ?? placeholder}
      className={cn(
        'inline-flex h-[30px] max-w-full flex-none items-center gap-1.5 rounded-lg bg-secondary px-2.5 text-left text-[12.5px] font-medium text-foreground transition-[background-color,transform] duration-150 outline-none hover:bg-secondary-hover focus-visible:ring-2 focus-visible:ring-ring/50 active:scale-[.985] disabled:pointer-events-none disabled:opacity-55',
        className,
      )}
    >
      <Dot tone={tone} />
      <span className="min-w-0 overflow-hidden text-ellipsis whitespace-nowrap">{name || placeholder}</span>
      <svg viewBox="0 0 24 24" width="14" height="14" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" className="ml-auto shrink-0 text-muted-foreground" aria-hidden="true">
        <path d="m6 9 6 6 6-6" />
      </svg>
    </button>
  )
}

export function TopBar({ onRefresh, view, onNav, onPrefetch = prefetchView, hasUnsavedDraft = false }: { onRefresh: () => void; view: ViewId; onNav: (v: ViewId) => void; onPrefetch?: (v: ViewId) => void; hasUnsavedDraft?: boolean }) {
  const { online, setupRequired, rates, status, pendingChanges, intervalSec, busy, restarting } = useStore()
  const { openVersion } = useUpdate()
  const { mode, cycle } = useTheme()
  const [pendingOpen, setPendingOpen] = useState(false)
  const waiting = online ? status?.waiting : undefined
  const state = waiting || setupRequired ? 'warn' : online ? 'ok' : 'err'
  const stateText = waiting ? '连接中' : online ? '在线' : setupRequired ? '待配置' : '离线'
  const refreshSec = view === 'connections' ? 1 : intervalSec
  const ThemeIcon = mode === 'light' ? Sun : mode === 'dark' ? Moon : Monitor
  const themeLabel = mode === 'light' ? '亮色' : mode === 'dark' ? '暗色' : '跟随系统'

  return (
    <header className="relative z-30 flex h-[46px] flex-none items-center gap-2 px-3.5 max-[860px]:px-2.5">
      <button
        type="button"
        onClick={openVersion}
        title="查看版本与更新"
        aria-label="TSUI 版本与更新"
        className="-ml-1 flex flex-none items-center gap-1.5 rounded-lg px-1 py-1 pr-1.5 outline-none transition-colors hover:bg-secondary focus-visible:ring-2 focus-visible:ring-ring/50"
      >
        <span className="grid size-[22px] place-items-center rounded-md bg-foreground text-background">
          <svg viewBox="0 0 24 24" width="17" height="17" aria-hidden="true">
            <path d="M4 6.5h16M12 6.5v12" fill="none" stroke="currentColor" strokeWidth="2.1" strokeLinecap="round" />
          </svg>
        </span>
        <span className="text-sm font-semibold leading-none tracking-[.01em]">TSUI</span>
      </button>

      <div className="absolute left-1/2 top-1/2 -translate-x-1/2 -translate-y-1/2 max-[860px]:hidden">
        <TopNav view={view} onNav={onNav} onPrefetch={onPrefetch} />
      </div>

      <div className="ml-auto flex min-w-0 items-center gap-1">
        <span className="hidden h-[26px] items-center gap-2 whitespace-nowrap px-1.5 text-[11.5px] tabular-nums text-muted-foreground lg:inline-flex" title="实时速率">
          <span>
            <span className="text-primary">↓</span> <b className="font-medium text-fg-2">{bytes(rates.down)}/s</b>
          </span>
          <span>
            <span className="text-green">↑</span> <b className="font-medium text-fg-2">{bytes(rates.up)}/s</b>
          </span>
        </span>
        <span
          title={waiting ? [waiting.name, waiting.problem].filter(Boolean).join(' · ') : stateText}
          className="inline-flex h-[26px] items-center gap-1.5 whitespace-nowrap rounded-full bg-secondary px-2.5 text-[11.5px] text-fg-2 max-[860px]:px-2"
        >
          <Dot tone={state} className={waiting ? 'animate-pulse-dot' : undefined} />
          <span className="max-[860px]:hidden">{stateText}</span>
        </span>
        <UpdateCapsule />
        {pendingChanges.length > 0 && (
          <button
            type="button"
            onClick={() => setPendingOpen(true)}
            title="查看应用状态尚未确认的改动"
            className="inline-flex h-[26px] items-center gap-1.5 whitespace-nowrap rounded-full bg-amber-soft px-2.5 text-[11.5px] font-medium text-amber transition-colors hover:brightness-95"
          >
            <Dot tone="warn" className={restarting ? 'animate-pulse-dot' : undefined} />
            {restarting ? '重启中…' : `${pendingChanges.length} 项待确认`}
          </button>
        )}
        {busy && !restarting && <span className="hidden text-[11px] text-primary sm:inline">正在处理…</span>}
        <span className="hidden px-1 text-[11px] tabular-nums text-faint xl:inline" title={`当前视图每 ${refreshSec} 秒刷新`}>
          {refreshSec}s
        </span>
        <Button variant="ghost" size="icon" onClick={cycle} title={`外观：${themeLabel}（点击切换）`} aria-label={`切换外观，当前${themeLabel}`}>
          <ThemeIcon className="size-4" />
        </Button>
        <Button variant="ghost" size="icon" onClick={onRefresh} title="刷新当前视图" aria-label="刷新当前视图">
          <RefreshCw className="size-4" />
        </Button>
      </div>

      <PendingDialog open={pendingOpen} onOpenChange={setPendingOpen} />
      <UpdateDialog hasUnsavedDraft={hasUnsavedDraft} />
    </header>
  )
}

function TopNav({ view, onNav, onPrefetch }: { view: ViewId; onNav: (v: ViewId) => void; onPrefetch: (v: ViewId) => void }) {
  // 顶栏是导航，高亮直接跟随当前视图。
  return (
    <nav
      aria-label="页面"
      className="relative inline-flex items-center rounded-lg bg-transparent p-0.5"
    >
      {NAV.map((n) => {
        const active = view === n.id
        return (
          <button
            key={n.id}
            type="button"
            data-go={n.id}
            aria-current={active ? 'page' : undefined}
            title={`${n.label} (${n.key})`}
            onClick={() => onNav(n.id)}
            onPointerEnter={() => onPrefetch(n.id)}
            onFocus={() => onPrefetch(n.id)}
            className={cn(
              'relative z-[1] h-6 rounded-md px-3 text-[12.5px] whitespace-nowrap transition-[background-color,color,box-shadow] duration-150 outline-none focus-visible:ring-2 focus-visible:ring-ring/50',
              active
                ? 'bg-seg-thumb font-medium text-foreground shadow-seg'
                : 'text-ctl hover:text-fg-2',
            )}
          >
            {n.label}
          </button>
        )
      })}
    </nav>
  )
}

export function BottomNav({ view, onNav, onPrefetch = prefetchView }: { view: ViewId; onNav: (v: ViewId) => void; onPrefetch?: (v: ViewId) => void }) {
  return (
    <nav
      aria-label="页面"
      className="z-30 grid h-[54px] flex-none grid-cols-7 border-t border-line bg-card px-1 pb-[env(safe-area-inset-bottom,0px)] pt-[3px] min-[861px]:hidden"
    >
      {NAV.map((n) => {
        const active = view === n.id
        return (
          <button
            key={n.id}
            type="button"
            onClick={() => onNav(n.id)}
            onPointerEnter={() => onPrefetch(n.id)}
            onFocus={() => onPrefetch(n.id)}
            aria-current={active ? 'page' : undefined}
            className={cn(
              'flex flex-col items-center justify-center gap-0.5 rounded-[9px] text-[10.5px] transition-[color,background-color,transform] duration-150 active:scale-[.96]',
              active ? 'bg-secondary font-medium text-foreground' : 'text-muted-foreground',
            )}
          >
            {n.icon}
            {n.label}
          </button>
        )
      })}
    </nav>
  )
}

export function OfflineBanner({ onRetry, onSetup }: { onRetry: () => void; onSetup: () => void }) {
  const { online, setupRequired, localConfig, busy, runBusy, errors } = useStore()
  if (online) return null
  if (setupRequired) {
    return (
      <div className="mb-3 flex flex-wrap items-center gap-2.5 rounded-xl border border-line bg-primary-soft px-3.5 py-2 text-xs text-fg-2">
        <span className="min-w-0 flex-1">等待首次配置。添加节点或导入订阅后，TSUI 会自动启动内核。</span>
        <Button size="sm" variant="secondary" onClick={onSetup}>
          前往订阅
        </Button>
      </div>
    )
  }
  if (!errors.status) return null
  const restart = async () => {
    try {
      await runBusy(() => api.restartKernel())
    } catch (e) {
      notify('启动内核失败', e instanceof Error ? e.message : undefined, 'error')
    }
  }
  return (
    <div className="mb-3 flex flex-wrap items-center gap-2.5 rounded-xl border border-line bg-destructive-soft px-3.5 py-2 text-xs text-fg-2">
      <WifiOff size={14} className="shrink-0 text-destructive" />
      <span className="min-w-0 flex-1">内核离线 · 正在重连。页面保留上次读数，恢复后自动刷新。</span>
      {localConfig && (
        <Button size="sm" variant="secondary" disabled={busy} onClick={() => void restart()}>
          启动内核
        </Button>
      )}
      <Button size="sm" variant="ghost" onClick={onRetry}>
        立即重试
      </Button>
    </div>
  )
}

/** 页面说明 + 操作区：magpie 顶部那行提示文字的位置和语气。 */
export function PageHead({ hint, actions, children }: { hint?: ReactNode; actions?: ReactNode; children?: ReactNode }) {
  return (
    <div className="flex min-h-[30px] flex-wrap items-center gap-x-2.5 gap-y-2 px-0.5">
      {hint && <p className="min-w-0 flex-1 basis-[220px] text-[12.5px] leading-relaxed text-muted-foreground">{hint}</p>}
      {children}
      {actions && <div className="ml-auto flex flex-none flex-wrap items-center gap-1.5">{actions}</div>}
    </div>
  )
}