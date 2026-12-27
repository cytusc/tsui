import { createContext, useCallback, useContext, useEffect, useMemo, useRef, useState, type ReactNode } from 'react'
import { notify } from './toast'
import * as api from './update'

const TASK_POLL_MS = 2000
const IDLE_POLL_MS = 300_000
const OFFLINE_POLL_MS = 15_000
const RECONNECT_DELAYS = [1000, 2000, 4000, 8000]
const LONG_DISCONNECT_MS = 90_000
const FETCH_TIMEOUT_MS = 5000
const FOCUS_RELOAD_MS = 15_000

export type UpdateDialogKind = 'version' | 'update' | null

export interface UpdateStore {
  snapshot: api.UpdateSnapshot | null
  loaded: boolean
  connected: boolean
  error: string | null
  dialog: UpdateDialogKind
  openVersion: () => void
  openUpdate: () => void
  closeDialog: () => void
  refresh: () => Promise<void>
  checkNow: () => Promise<api.CheckResult | null>
  checkingBusy: boolean
  install: (version: string) => Promise<{ ok: boolean; error?: string }>
  cancel: (taskId: string) => Promise<{ ok: boolean; error?: string }>
  mutating: boolean
  reconnecting: boolean
  disconnectedFor: number
  longDisconnected: boolean
}

const Ctx = createContext<UpdateStore | null>(null)

export function UpdateProvider({ children }: { children: ReactNode }) {
  const [snapshot, setSnapshot] = useState<api.UpdateSnapshot | null>(null)
  const [loaded, setLoaded] = useState(false)
  const [connected, setConnected] = useState(true)
  const [error, setError] = useState<string | null>(null)
  const [attempt, setAttempt] = useState(0)
  const [scheduleKey, setScheduleKey] = useState(0)
  const [disconnectedAt, setDisconnectedAt] = useState<number | null>(null)
  const [now, setNow] = useState(() => Date.now())
  const [dialog, setDialog] = useState<UpdateDialogKind>(null)
  const [checkingBusy, setCheckingBusy] = useState(false)
  const [mutating, setMutating] = useState(false)

  const snapshotRef = useRef<api.UpdateSnapshot | null>(null)
  const inflightRef = useRef<Promise<void> | null>(null)
  const notifiedRef = useRef(new Set<string>())
  const reloadRef = useRef(false)
  const lastSuccessRef = useRef(0)
  const checkingRef = useRef(false)
  const mutatingRef = useRef(false)

  const applySnapshot = useCallback((next: api.UpdateSnapshot) => {
    const prev = snapshotRef.current
    snapshotRef.current = next
    lastSuccessRef.current = Date.now()
    setSnapshot(next)
    setConnected(true)
    setError(null)
    setDisconnectedAt(null)
    setAttempt(0)
    const task = next.task
    // The first snapshot can contain a completed task from a previous session.
    if (task?.phase === 'done' && task.to && prev && (prev.task?.id !== task.id || prev.task.phase !== 'done')) {
      const key = `tsu.update.notified.${task.id}`
      let seen = notifiedRef.current.has(task.id)
      let canRemember = true
      try {
        if (localStorage.getItem(key) === '1') seen = true
        else localStorage.setItem(key, '1')
      } catch {
        canRemember = false
      }
      if (!seen) {
        notifiedRef.current.add(task.id)
        notify(`已更新至 v${task.to}`, undefined, 'success')
        if (canRemember && !reloadRef.current) {
          reloadRef.current = true
          window.setTimeout(() => window.location.reload(), 1000)
        }
      }
    }
    if (
      task?.phase === 'failed' &&
      prev?.task &&
      prev.task.id === task.id &&
      api.isActivePhase(prev.task.phase)
    ) {
      notify('更新失败', task.error ?? undefined, 'error')
    }
  }, [])

  const runLoad = useCallback(async () => {
    const controller = new AbortController()
    const timer = window.setTimeout(() => controller.abort(), FETCH_TIMEOUT_MS)
    try {
      const next = await api.readUpdate(controller.signal)
      applySnapshot(next)
    } catch (e) {
      const active = api.isActivePhase(snapshotRef.current?.task?.phase)
      setConnected(false)
      setError(e instanceof Error ? e.message : '无法读取更新状态')
      if (active) {
        setDisconnectedAt((prev) => prev ?? Date.now())
        setAttempt((n) => n + 1)
      }
    } finally {
      window.clearTimeout(timer)
      setLoaded(true)
    }
  }, [applySnapshot])

  const load = useCallback(
    async (force = false) => {
      if (inflightRef.current) {
        if (!force) return
        await inflightRef.current
      }
      const run = runLoad()
      inflightRef.current = run
      try {
        await run
      } finally {
        if (inflightRef.current === run) inflightRef.current = null
        setScheduleKey((key) => key + 1)
      }
    },
    [runLoad],
  )

  // 打开页面先读一次缓存；之后按任务阶段或 5 分钟周期读取
  useEffect(() => {
    void load()
  }, [load])

  const reconnecting = Boolean(snapshot && api.isActivePhase(snapshot.task?.phase) && !connected)
  const disconnectedFor = reconnecting && disconnectedAt ? Math.max(0, now - disconnectedAt) : 0
  const longDisconnected = disconnectedFor >= LONG_DISCONNECT_MS

  useEffect(() => {
    if (!loaded || document.hidden) return
    const active = api.isActivePhase(snapshot?.task?.phase)
    let delay: number
    if (active) {
      if (longDisconnected) return
      delay = connected
        ? TASK_POLL_MS
        : RECONNECT_DELAYS[Math.min(Math.max(attempt - 1, 0), RECONNECT_DELAYS.length - 1)]
    } else if (snapshot?.checking) {
      delay = TASK_POLL_MS
    } else {
      delay = connected ? IDLE_POLL_MS : OFFLINE_POLL_MS
    }
    const timer = window.setTimeout(() => {
      if (!document.hidden) void load()
    }, delay)
    return () => window.clearTimeout(timer)
  }, [snapshot, connected, attempt, loaded, scheduleKey, load, longDisconnected])

  // 恢复前台或重新聚焦时补读缓存
  useEffect(() => {
    const onVisible = () => {
      if (!document.hidden) void load()
    }
    const onFocus = () => {
      if (document.hidden) return
      if (Date.now() - lastSuccessRef.current > FOCUS_RELOAD_MS) void load()
    }
    document.addEventListener('visibilitychange', onVisible)
    window.addEventListener('focus', onFocus)
    return () => {
      document.removeEventListener('visibilitychange', onVisible)
      window.removeEventListener('focus', onFocus)
    }
  }, [load])

  useEffect(() => {
    if (!reconnecting || longDisconnected) return
    setNow(Date.now())
    const timer = window.setInterval(() => setNow(Date.now()), 1000)
    return () => window.clearInterval(timer)
  }, [reconnecting, longDisconnected])

  const refresh = useCallback(async () => {
    setAttempt(0)
    setDisconnectedAt(null)
    await load(true)
  }, [load])

  const openVersion = useCallback(() => {
    setDialog('version')
    void load(true)
  }, [load])

  const openUpdate = useCallback(() => {
    setDialog('update')
    void load(true)
  }, [load])

  const closeDialog = useCallback(() => setDialog(null), [])

  const checkNow = useCallback(async () => {
    if (checkingRef.current) return null
    checkingRef.current = true
    setCheckingBusy(true)
    try {
      const result = await api.checkUpdate()
      if (!result.accepted && result.retry_at) {
        const wait = Math.max(0, result.retry_at * 1000 - Date.now())
        notify('检查更新受限', `请 ${api.formatDuration(wait)} 后再试`, 'warning')
      } else if (result.coalesced) {
        notify('正在检查更新', '已合并到正在执行的检查', 'success')
      }
      await load(true)
      return result
    } catch (e) {
      notify('检查更新失败', e instanceof Error ? e.message : undefined, 'error')
      return null
    } finally {
      checkingRef.current = false
      setCheckingBusy(false)
    }
  }, [load])

  const install = useCallback(
    async (version: string) => {
      if (mutatingRef.current) return { ok: false, error: '操作进行中，请稍候' }
      mutatingRef.current = true
      setMutating(true)
      try {
        await api.installUpdate(version)
        await load(true)
        return { ok: true }
      } catch (e) {
        const message = e instanceof Error ? e.message : '无法开始更新'
        notify('无法开始更新', message, 'error')
        await load(true)
        return { ok: false, error: message }
      } finally {
        mutatingRef.current = false
        setMutating(false)
      }
    },
    [load],
  )

  const cancel = useCallback(
    async (taskId: string) => {
      if (mutatingRef.current) return { ok: false, error: '操作进行中，请稍候' }
      mutatingRef.current = true
      setMutating(true)
      try {
        await api.cancelUpdate(taskId)
        await load(true)
        return { ok: true }
      } catch (e) {
        const message = e instanceof Error ? e.message : '取消更新失败'
        notify('取消更新失败', message, 'error')
        await load(true)
        return { ok: false, error: message }
      } finally {
        mutatingRef.current = false
        setMutating(false)
      }
    },
    [load],
  )


  const value = useMemo<UpdateStore>(
    () => ({
      snapshot,
      loaded,
      connected,
      error,
      dialog,
      openVersion,
      openUpdate,
      closeDialog,
      refresh,
      checkNow,
      checkingBusy,
      install,
      cancel,
      mutating,
      reconnecting,
      disconnectedFor,
      longDisconnected,
    }),
    [
      snapshot,
      loaded,
      connected,
      error,
      dialog,
      openVersion,
      openUpdate,
      closeDialog,
      refresh,
      checkNow,
      checkingBusy,
      install,
      cancel,
      mutating,
      reconnecting,
      disconnectedFor,
      longDisconnected,
    ],
  )

  return <Ctx.Provider value={value}>{children}</Ctx.Provider>
}

export function useUpdate(): UpdateStore {
  const store = useContext(Ctx)
  if (!store) throw new Error('UpdateProvider missing')
  return store
}