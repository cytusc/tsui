import type { Conn, DnsDecision, DnsPanel, Fields, NodeInfo, Provider, SaveResult, Status } from './model'
import { setLaneLabels } from './model'
export type { Conn, DnsDecision, DnsPanel, Fields, NodeInfo, ProbeResult, Provider, SaveResult, Status } from './model'
export { GROUPS, groupLabel, isBuiltinDomain, validDomain } from './model'

class RequestRejected extends Error {}

export async function request<T>(path: string, body?: unknown, signal?: AbortSignal): Promise<T> {
  const response = await fetch(`/api/${path}`, body === undefined ? { signal } : {
    method: 'POST',
    headers: { 'Content-Type': 'application/json', 'X-TSUI': 'panel' },
    body: JSON.stringify(body),
  })
  const data = await response.json()
  if (!response.ok) {
    const message = data.error ?? `HTTP ${response.status}`
    if (message.includes('保存未确认') || (body !== undefined && [502, 503, 504].includes(response.status))) {
      throw new Error(message)
    }
    throw new RequestRejected(message)
  }
  return data as T
}

let lastRuntime: string | undefined
let statusSequence = 0
let recordedStatusSequence = 0

export async function readStatus(signal?: AbortSignal): Promise<Status> {
  const sequence = ++statusSequence
  const data = await request<Status>('status', undefined, signal)
  if (data.runtime && sequence > recordedStatusSequence) {
    lastRuntime = data.runtime
    recordedStatusSequence = sequence
  }
  return {
    ...data,
    lanes: data.lanes ?? [],
    stats: {
      bytes_down: data.stats?.bytes_down ?? 0,
      bytes_up: data.stats?.bytes_up ?? 0,
      rtt_ms: data.stats?.rtt_ms ?? null,
      active_connections: data.stats?.active_connections,
      total_connections: data.stats?.total_connections,
    },
  }
}

export const readConnections = async () => (await request<Conn[] | null>('connections')) ?? []
export async function readNames() {
  const data = await request<{ enabled?: boolean; recent?: DnsDecision[] }>('names')
  return { enabled: data.enabled, recent: (data.recent ?? []).map((row) => ({ ...row, addrs: row.addrs ?? [] })) }
}

export async function readLogs(since: number) {
  const data = await request<{ last: number; lines: { text: string }[] }>(`logs?since=${since}`)
  return { lines: data.lines ?? [], next: data.last }
}

export async function readFields(signal?: AbortSignal): Promise<Fields> {
  const data = await request<Fields>('fields', undefined, signal)
  setLaneLabels(data.lane_labels)
  return {
    ...data,
    lanes: data.lanes ?? {},
    direct: data.direct ?? [],
    route_rules: data.route_rules ?? [],
    lane_labels: data.lane_labels ?? {},
    group_order: data.group_order ?? [],
    apps_direct: data.apps_direct ?? [],
    apps_proxy: data.apps_proxy ?? [],
    gateway_lan: data.gateway_lan ?? [],
    dns: data.dns ?? [],
    names_domestic: data.names_domestic ?? [],
    names_probe: data.names_probe ?? [],
  }
}

export interface HostDevice {
  ip: string
  mac?: string
}

export async function readDevices(): Promise<HostDevice[]> {
  const data = await request<{ devices?: HostDevice[] } | HostDevice[]>('devices')
  return Array.isArray(data) ? data : (data.devices ?? [])
}

export const readProvider = () => request<Provider>('provider')
export type ProbeMode = 'ping' | 'urltest'
export const probeLab = (index: number, id?: string, mode?: ProbeMode) =>
  request<NodeInfo>(`nodes?probe=${index}${id ? `&id=${encodeURIComponent(id)}` : ''}${mode ? `&mode=${mode}` : ''}`)
export const listNodes = () => request<NodeInfo[] | null>('nodes?list=1')
export const probeNodes = () => request<{ nodes: NodeInfo[] | null; probed: boolean }>('nodes?details=1')
interface ApplyResponse {
  restart_from?: string
  apply_error?: string
  warning?: string
}

interface ApplyTask {
  from: string
  phase: 'queued' | 'running' | 'applied' | 'cancelled' | 'failed'
  error?: string
}

export interface ApplyNotice {
  from?: string
  label: string
  error?: string
  warning?: string
}

const applyListeners = new Set<(notice: ApplyNotice) => void>()
export function onApply(listener: (notice: ApplyNotice) => void) {
  applyListeners.add(listener)
  return () => { applyListeners.delete(listener) }
}

const labels: Record<string, string> = {
  field: '设置', fields: '设置', mode: '接管模式', group: '分流组', rule: '路由规则',
  entry: '分流规则', 'entry/remove': '分流规则', 'groups/order': '分流规则顺序',
  'groups/rename': '分流组名称',
  'groups/defaults': '默认规则', 'groups/refresh': '默认规则', subscribe: '订阅',
  'subscribe/remove': '订阅', 'nodes/add': '节点', 'nodes/remove': '节点',
  'dns/save': '过滤 DNS 上游', switch: '分流出口', restart: '配置',
}

function announceApply(path: string, result: ApplyResponse) {
  const notice = { from: result.restart_from, label: labels[path] ?? path, error: result.apply_error, warning: result.warning }
  if (notice.from || notice.error || notice.warning) {
    applyListeners.forEach((listener) => listener(notice))
  }
  return { applying: Boolean(notice.from), applyError: notice.error }
}

export const readApply = (from?: string) => request<ApplyTask | null>(
  from ? `apply?from=${encodeURIComponent(from)}` : 'apply',
  undefined,
  AbortSignal.timeout(2000),
)

export async function waitForApply(from: string, signal: AbortSignal) {
  const deadline = Date.now() + 45_000
  while (!signal.aborted) {
    const [task, status] = await Promise.all([
      readApply(from).catch(() => null),
      readStatus(AbortSignal.timeout(2000)).catch(() => null),
    ])
    if (task?.phase === 'failed' || task?.phase === 'cancelled') {
      return { error: task.error ?? '内核重新加载失败', cancelled: task.phase === 'cancelled' }
    }
    if (status?.runtime && status.runtime !== from) return {}
    if (Date.now() >= deadline && task?.phase !== 'queued' && task?.phase !== 'running') {
      return { error: '暂时无法确认内核是否已重新加载' }
    }
    await new Promise((resolve) => setTimeout(resolve, 750))
  }
  return {}
}

async function apply<T extends ApplyResponse>(path: string, body: Record<string, unknown>) {
  const result = await request<T>(path, body)
  return { ...result, ...announceApply(path, result) }
}

export async function switchExit(lane: string | null, exit: string, id?:string) {
  const result = await apply<ApplyResponse & { restart: boolean }>('switch', { lane, exit, id })
  if (result.restart && !result.applying && !result.applyError) {
    return { ...result, ...announceApply('switch', { apply_error: '当前面板无法重启内核' }) }
  }
  return result
}

interface NodeConfigSave {
  starting?: boolean
  start_error?: string
}
export const subscribe = (url: string) => apply<ApplyResponse & NodeConfigSave & { nodes: number | null }>('subscribe', { url })
export const removeSubscription = () => apply<ApplyResponse & NodeConfigSave & { removed: number }>('subscribe/remove', {})
export const addNodes = (uri: string) => apply<ApplyResponse & NodeConfigSave & { added: number; skipped: number }>('nodes/add', { uri })
export const removeNode = (name: string) => apply<ApplyResponse & NodeConfigSave & { removed: number; name?: string }>('nodes/remove', { name })
export async function restartKernel() {
  const result = await apply<ApplyResponse>('restart', {})
  if (result.applyError) throw new Error(result.applyError)
}

export interface FieldChange { field: string; value: string | boolean }

function matchesFields(fields: Fields, edits: FieldChange[]) {
  const actual: Record<string, unknown> = { ...fields }
  return edits.every(({ field, value }) => {
    const item = actual[field]
    if (Array.isArray(item) && typeof value === 'string') {
      return item.join(',') === (value === '-' ? '' : value.split(',').map((part) => part.trim()).join(','))
    }
    if (typeof item === 'number') return item === Number(value)
    return item === value
  })
}

async function reconcileSave(path: string, body: unknown, previous: string | undefined): Promise<SaveResult> {
  let edits: FieldChange[] = []
  if (path === 'fields') {
    edits = (body as { fields: FieldChange[] }).fields
  } else if (path === 'field') {
    edits = [body as FieldChange]
  } else if (path === 'mode') {
    const { mode } = body as { mode: string }
    if (mode) {
      edits = [
        { field: 'gateway_enabled', value: mode !== 'off' },
        { field: 'china_direct', value: mode === 'rule' },
      ]
    }
  }
  if (edits.length) {
    const deadline = Date.now() + 14_000
    do {
      const [fields, status, task] = await Promise.all([
        readFields(AbortSignal.timeout(2000)).catch(() => null),
        readStatus(AbortSignal.timeout(2000)).catch(() => null),
        readApply(previous).catch(() => null),
      ])
      const restartInProgress = task?.phase === 'queued' || task?.phase === 'running'
      if (fields && matchesFields(fields, edits)) {
        if (previous && status?.runtime && status.runtime !== previous) return { ok: true }
        if (restartInProgress) {
          return { ok: true, ...announceApply(path, { restart_from: task.from }) }
        }
        return { ok: true, ...announceApply(path, { apply_error: task?.error ?? '已确认配置写入，内核加载状态尚未确认' }) }
      }
      if (fields && status && !restartInProgress) break
      await new Promise((resolve) => setTimeout(resolve, 750))
    } while (Date.now() < deadline)
  }
  return { ok: false, error: '保存结果未确认，请检查已保存配置后再试' }
}

const save = async (path: string, body: Record<string, unknown>): Promise<SaveResult> => {
  const previous = lastRuntime
  try {
    const result = await apply<ApplyResponse & { ok?: boolean; note?: string; id?: string }>(path, body)
    return { ok: result.ok !== false, report: result.note || undefined, applying: result.applying, applyError: result.applyError, id: result.id }
  } catch (error) {
    return error instanceof RequestRejected ? { ok: false, error: error.message } : reconcileSave(path, body, previous)
  }
}

export const saveField = (_kind: 'toggle' | 'text', field: string, value: string | boolean) => save('field', { field, value })
export const saveFields = (fields: FieldChange[]) => save('fields', { fields })
export const setMode = (mode: 'off' | 'rule' | 'global') => save('mode', { mode })
export const createGroup = (name: string) => save('group', { name })
export const renameGroup = (id: string, name: string) => save('groups/rename', { id, name })
export const addRule = (spec: string) => save('rule', { spec })
export const addDirect = (value: string) => save('entry', { kind: 'direct', value })
export const addApp = (value: string) => save('entry', { kind: 'app', value })
export const removeEntry = (kind: 'direct' | 'app' | 'rule', value: string) => save('entry/remove', { kind, value })
export const reorderGroups = (order: string[]) => save('groups/order', { order })
export const installDefaultRules = () => save('groups/defaults', {})
export const refreshDefaultRules = () => save('groups/refresh', {})

let strategies: Record<string, { mode: string }> = {}
export async function readHost() {
  const host = await request<{ gateway: boolean; gateway_mode?: boolean; strategies: typeof strategies | null; local?: boolean; restart_needs_admin?: boolean }>('host')
  strategies = host.strategies ?? {}
  return {
    gateway: host.gateway,
    gatewayMode: host.gateway_mode !== false,
    local: host.local === true,
    restartNeedsAdmin: host.restart_needs_admin === true,
  }
}
export const getStrategy = (lane: string) => strategies[lane]?.mode ?? 'manual'
export async function setStrategy(lane: string, mode: string): Promise<SaveResult> {
  const result = await save('strategy', { lane, mode })
  if (result.ok) strategies = { ...strategies, [lane]: { mode } }
  return result
}

export const dnsRead = () => request<DnsPanel>('dns')
export const dnsSave = (addr: string) => apply<ApplyResponse & DnsPanel>('dns/save', { addr })
export const dnsTest = (domain: string) => request<DnsPanel>('dns/test', { domain })
export const reloadConfig = () => apply<ApplyResponse & { ok: true }>('reload', {})
export interface GatewayEvent { time: string; text: string }
export const readEvents = () => request<GatewayEvent[]>('events')
export interface PreviewResult {
  address: string
  rule: string
  target: string
  group: string
  configured: string | null
  running: string | null
  dns: string | null
  caveat: string | null
  lines: string[]
  row: number | null
}
export const preview = (addr: string) => request<PreviewResult>(`preview?addr=${encodeURIComponent(addr)}`)
