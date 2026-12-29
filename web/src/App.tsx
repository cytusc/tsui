import { lazy, Suspense, useCallback, useEffect, useMemo, useState } from 'react'
import { StoreProvider, useStoreMeta, type Key } from '@/lib/store'
import { UpdateProvider } from '@/lib/update-store'
import { BottomNav, NAV, OfflineBanner, TopBar, prefetchView, type ViewId } from '@/components/chrome'
import { Skeleton } from '@/components/ui/skeleton'
import { Toaster } from '@/components/ui/sonner'
import { Overview } from '@/views/Overview'
import type { LocateTarget } from '@/views/Rules'
import type { SettingsDraft } from '@/views/Settings'
import { cn } from '@/lib/utils'

// 首屏只加载概览；其余视图按需加载，主包少装几个页面的代码。
const Flow = lazy(() => import('@/views/Flow').then((m) => ({ default: m.Flow })))
const Connections = lazy(() => import('@/views/Connections').then((m) => ({ default: m.Connections })))
const Logs = lazy(() => import('@/views/Logs').then((m) => ({ default: m.Logs })))
const Rules = lazy(() => import('@/views/Rules').then((m) => ({ default: m.Rules })))
const ProviderView = lazy(() => import('@/views/Provider').then((m) => ({ default: m.ProviderView })))
const Settings = lazy(() => import('@/views/Settings').then((m) => ({ default: m.Settings })))

const KEYS: Record<ViewId, Key[]> = {
  overview: ['status', 'fields', 'nodes'],
  flow: ['status', 'fields', 'connections', 'names'],
  connections: ['connections', 'names', 'status', 'domains'],
  logs: ['logs'],
  rules: ['fields', 'status'],
  provider: ['provider', 'status'],
  settings: ['fields', 'status'],
}
const LOCAL_OVERVIEW_KEYS: Key[] = [...KEYS.overview, 'logs']
const FILL_VIEWS: ReadonlySet<ViewId> = new Set(['connections', 'logs'])

function viewKeys(view: ViewId, gatewayTools: boolean, gatewayMode: boolean): Key[] {
  if (view === 'overview') return gatewayTools ? [...KEYS.overview, 'events'] : LOCAL_OVERVIEW_KEYS
  const wantsEvents = view === 'flow' ? gatewayTools : view === 'logs' ? gatewayTools && gatewayMode : false
  return wantsEvents ? [...KEYS[view], 'events'] : KEYS[view]
}

function ViewFallback() {
  return (
    <div className="mx-auto flex w-full max-w-[1160px] flex-col gap-3">
      <div className="flex items-center gap-2 px-0.5 py-1">
        <Skeleton className="h-3 w-56" />
      </div>
      <div className="overflow-hidden rounded-xl border border-line bg-card">
        {Array.from({ length: 6 }, (_, i) => (
          <div key={i} className="flex min-h-[46px] items-center gap-3 border-b border-line-2 px-3.5 last:border-b-0">
            <Skeleton className="size-1.5 rounded-full" />
            <div className="flex-1 space-y-1.5">
              <Skeleton className="h-3 w-28" />
              <Skeleton className="h-2.5 w-44" />
            </div>
            <Skeleton className="h-6 w-20 rounded-lg" />
          </div>
        ))}
      </div>
    </div>
  )
}

function Shell() {
  const [view, setView] = useState<ViewId>('overview')
  const [draft, setDraft] = useState<SettingsDraft>({})
  const [locate, setLocate] = useState<LocateTarget | null>(null)
  const { refresh, gatewayMode, gatewayTools, pilot } = useStoreMeta()
  const unavailable = pilot && (view === 'flow' || view === 'rules' || view === 'logs')
  const keys = useMemo(() => {
    if (!pilot) return viewKeys(view, gatewayTools, gatewayMode)
    if (view === 'overview') return KEYS.overview
    if (view === 'connections') return ['status', 'connections'] as Key[]
    if (view === 'provider' || view === 'settings') return KEYS[view]
    return ['status'] as Key[]
  }, [view, gatewayTools, gatewayMode, pilot])
  const fill = FILL_VIEWS.has(view)

  useEffect(() => {
    void refresh(keys, true)
  }, [keys, refresh])

  // 首屏稳定后，借主线程空闲把其余视图的分包取回并求值，之后切换无需等待加载。
  useEffect(() => {
    const run = () => {
      for (const id of ['flow', 'connections', 'logs', 'rules', 'provider', 'settings'] as const) prefetchView(id)
    }
    if (typeof window.requestIdleCallback === 'function') {
      const handle = window.requestIdleCallback(run, { timeout: 4000 })
      return () => window.cancelIdleCallback(handle)
    }
    const timer = setTimeout(run, 2000)
    return () => clearTimeout(timer)
  }, [])

  // 数字键 1–7 快速切换视图（输入框内与带修饰键时忽略）
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.metaKey || e.ctrlKey || e.altKey) return
      const t = e.target as HTMLElement | null
      if (t && (t.tagName === 'INPUT' || t.tagName === 'TEXTAREA' || t.tagName === 'SELECT' || t.isContentEditable)) return
      const hit = NAV.find((n) => n.key === e.key)
      if (hit) setView(hit.id)
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [])

  const onRefresh = useCallback(() => void refresh(keys), [refresh, keys])

  const onLocateRule = useCallback((target?: LocateTarget) => {
    setLocate(target ?? {})
    setView('rules')
  }, [])
  const onLocated = useCallback(() => setLocate(null), [])

  return (
    <div className="flex h-dvh flex-col overflow-hidden bg-background text-foreground">
      <TopBar onRefresh={onRefresh} view={view} onNav={setView} hasUnsavedDraft={Object.keys(draft).length > 0} />

      <main className="min-h-0 min-w-0 flex-1 overflow-y-auto overflow-x-hidden">
        <div className={cn('px-3.5 pt-1.5 lg:px-6', fill ? 'flex h-full flex-col pb-3' : 'pb-8')}>
          <div className="mx-auto w-full max-w-[1160px] shrink-0">
            <OfflineBanner onRetry={onRefresh} onSetup={() => setView('provider')} />
          </div>
          {unavailable ? (
            <p className="mx-auto mt-3 max-w-[1160px] rounded-xl border border-line bg-card px-3.5 py-2.5 text-xs text-muted-foreground">
              此功能在 TsuLab 试点中不可用。
            </p>
          ) : <Suspense fallback={<ViewFallback />}>
            {view === 'overview' && <Overview onLocateRule={onLocateRule} />}
            {view === 'flow' && <Flow onLocateRule={onLocateRule} />}
            {view === 'connections' && <Connections onLocateRule={onLocateRule} />}
            {view === 'logs' && <Logs gatewayMode={gatewayMode} />}
            {view === 'rules' && <Rules locate={locate} onLocated={onLocated} />}
            {view === 'provider' && <ProviderView />}
            {view === 'settings' && <Settings gatewayMode={gatewayMode} draft={draft} setDraft={setDraft} />}
          </Suspense>}
        </div>
      </main>

      <BottomNav view={view} onNav={setView} />
    </div>
  )
}

export default function App() {
  return (
    <StoreProvider>
      <UpdateProvider>
        <Shell />
        <Toaster />
      </UpdateProvider>
    </StoreProvider>
  )
}