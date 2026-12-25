export type TaskPhase = 'downloading' | 'verifying' | 'installing' | 'restarting' | 'done' | 'failed' | 'cancelled'

export interface UpdateCandidate {
  version: string
  tag: string
  published_at: string
  notes: string
  release_url: string
  asset_name: string
  size: number
  unpacked_bytes: number
  min_version: string
  layout: number
  restart: string[]
  installable: boolean
  blocked_reason?: string | null
  transition?: UpdateCandidate | null
}

export interface UpdateTask {
  id: string
  from: string
  to: string
  phase: TaskPhase
  downloaded: number
  total: number
  started_at: number
  updated_at: number
  error?: string | null
  stage?: string | null
  rollback?: string | null
}

export interface UpdateSnapshot {
  current: string
  platform: string
  platform_label: string
  install_supported: boolean
  blocked_reason?: string | null
  dev: boolean
  checked_at: number
  succeeded_at: number
  last_error?: string | null
  needs_recheck: boolean
  checking: boolean
  next_check_at: number
  manual_retry_at?: number | null
  candidate?: UpdateCandidate | null
  task?: UpdateTask | null
}

export interface CheckResult {
  accepted: boolean
  coalesced?: boolean
  retry_at?: number
}

async function updateRequest<T>(path: string, body?: object, signal?: AbortSignal): Promise<T> {
  const response = await fetch(
    `/api/${path}`,
    body === undefined
      ? { signal }
      : {
          method: 'POST',
          headers: { 'Content-Type': 'application/json', 'X-TSUI': 'panel' },
          body: JSON.stringify(body),
          signal,
        },
  )
  let data: unknown = null
  try {
    data = await response.json()
  } catch {
    /* 非 JSON 响应按 HTTP 状态报错 */
  }
  if (!response.ok) {
    const message = (data as { error?: string } | null)?.error ?? `HTTP ${response.status}`
    throw new Error(message)
  }
  return data as T
}

export function readUpdate(signal?: AbortSignal) {
  return updateRequest<UpdateSnapshot>('update', undefined, signal)
}

export function checkUpdate() {
  return updateRequest<CheckResult>('update/check', {})
}

export function installUpdate(version: string) {
  return updateRequest<{ task_id: string; phase: TaskPhase }>('update/install', { version })
}

export function cancelUpdate(taskId: string) {
  return updateRequest<{ ok: boolean }>('update/cancel', { task_id: taskId })
}

const ACTIVE_PHASES: ReadonlySet<string> = new Set(['downloading', 'verifying', 'installing', 'restarting'])

export function isActivePhase(phase?: string | null): boolean {
  return Boolean(phase && ACTIVE_PHASES.has(phase))
}

export function phaseText(phase: TaskPhase): string {
  switch (phase) {
    case 'downloading':
      return '正在下载'
    case 'verifying':
      return '校验安装包'
    case 'installing':
      return '正在安装'
    case 'restarting':
      return '正在重启并验证'
    case 'done':
      return '更新完成'
    case 'failed':
      return '更新失败'
    case 'cancelled':
      return '已取消下载'
  }
}

const COMPONENT_LABELS: Record<string, string> = {
  web: 'Web 面板资源',
  panel: 'Web 面板',
  tray: '托盘与主程序',
  app: 'TSUI 主程序',
  cli: 'tsubasa-cli 命令行工具',
  'tsu-dns': 'tsu-dns 配套组件',
  gateway: '网关组件',
  kernel: '受管内核',
}

export function componentLabel(name: string): string {
  return COMPONENT_LABELS[name] ?? name
}

export function formatWhen(sec?: number | null): string {
  if (!sec) return '尚未检查'
  const date = new Date(sec * 1000)
  const now = new Date()
  const sameDay = date.toDateString() === now.toDateString()
  const time = date.toLocaleTimeString('zh-CN', { hour12: false, hour: '2-digit', minute: '2-digit' })
  if (sameDay) return `今天 ${time}`
  return date.toLocaleString('zh-CN', { hour12: false, month: 'numeric', day: 'numeric', hour: '2-digit', minute: '2-digit' })
}

export function formatReleaseDate(iso?: string | null): string {
  if (!iso) return ''
  const date = new Date(iso)
  if (Number.isNaN(date.getTime())) return ''
  return date.toLocaleDateString('zh-CN', { year: 'numeric', month: 'long', day: 'numeric' })
}

export function formatDuration(ms: number): string {
  const total = Math.max(0, Math.ceil(ms / 1000))
  if (total < 60) return `${total} 秒`
  const minutes = Math.floor(total / 60)
  const seconds = total % 60
  return seconds ? `${minutes} 分 ${seconds} 秒` : `${minutes} 分钟`
}