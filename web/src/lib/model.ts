export interface LaneStatus {
  name: string
  exit: string
  rtt_ms: number | null
  connections: number
  on: string
  starting?: boolean
  closed?: boolean
}

export interface ServerPath {
  id: number
  active?: boolean
  dead?: boolean
  rtt_ms?: number | null
  loss?: number
  sent?: number
  received?: number
}

export interface ServerStatus {
  name: string
  connections: number
  in_use: boolean
  lanes: string[]
  loss?: number
  rtt_ms: number | null
  score?: number
  paths?: ServerPath[]
}

/** 内核 names 统计计数（字段可能随内核版本增减，未返回时按 0 处理）。 */
export interface NamesStats {
  questions?: number
  rules?: number
  blocked?: number
  direct?: number
  domestic?: number
  foreign?: number
  proxy?: number
  by_site?: number
  cached?: number
  probes?: number
  stale?: number
  failed?: number
  [key: string]: number | undefined
}

export interface Status {
  active: string
  /** Runtime exits loaded by the running Yamabiko process. */
  exits?: string[]
  version?: string
  runtime?: string
  kernel?: "tsu-lab"
  tun?: boolean
  offline?: boolean
  error?: string
  setup_required?: boolean
  waiting?: { name: string; problem: string }
  stats: { bytes_down: number; bytes_up: number; rtt_ms: number | null; active_connections?: number; total_connections?: number }
  lanes: LaneStatus[]
  servers?: ServerStatus[]
  names?: NamesStats
}

export interface Conn {
  proto: string
  remote: string
  domain?: string
  app: string
  pid: number | null
  local: string
}

export interface DnsDecision {
  type: string
  name: string
  verdict: string
  by: string
  addrs: string[]
  /** 最近一次查询时间（ISO 8601）。 */
  at?: string
  /** 同名查询累计次数。 */
  count?: number
  /** 命中的分流组（仅代理分流且已匹配分组时存在）。 */
  lane?: string
  site?: string
  asked?: string
  /** 发起查询的设备（内核提供时用于把光点归属到接入设备）。 */
  client?: string
  mac?: string
}

export interface Fields {
  active: string
  supports_lanes: boolean
  lanes: Record<string, string>
  names_enabled?: boolean
  tun: string
  tun_addr: string
  mtu: number
  tun_mtu: number
  china_direct: boolean
  direct: string[]
  route_rules: string[]
  /** 自建分流组的中文/自定义显示名，由 TSUI 侧车元数据提供（lane id 仍保持 ASCII）。 */
  lane_labels?: Record<string, string>
  /** 面板保存的分流组完整顺序（含 domestic），用于稳定恢复拖拽后的列表顺序。 */
  group_order?: string[]
  apps_direct: string[]
  apps_proxy: string[]
  fec_enabled: boolean
  /** yamabiko 的 route.ipv6：block 阻断 / direct 直连 / tunnel 走隧道 */
  route_ipv6: 'block' | 'direct' | 'tunnel'
  gateway_enabled?: boolean
  gateway_lan: string[]
  dns: string[]
  apps_enabled: boolean
  // ── 高级配置：与 yamabiko GET /config/fields 的字段名一致 ──
  transport: 'udp' | 'tcp' | 'auto' | 'faketcp' | 'faketcp-auto'
  tcp_sni: string
  tcp_insecure: boolean
  max_rate: string
  socks_listen: string
  window: string
  policy: 'auto' | 'padup' | 'split'
  calibrate: boolean
  pmtu: boolean
  keepalive: string
  hop: string
  reorder: boolean
  reorder_hold?: string
  reorder_depth?: number | null
  conn_window?: string
  paths: number
  fec_gen: number
  fec_min: number
  fec_target: number
  fec_harq: boolean
  cc_enabled: boolean
  obfs_enabled: boolean
  obfs_prefix: 'none' | 'tls'
  look: 'none' | 'quic' | 'tls'
  look_name: string
  domestic: string
  route_split?: 'system' | 'client'
  route_refresh: string
  names_auto?: boolean
  names_remember?: boolean
  names_domestic: string[]
  names_probe: string[]
  names_subnet: string
  names_serve_stale: string
  streams_tcp?: boolean
  streams_udp?: boolean
  apps_smart_dns: string
  control: string
  metrics: string
  socks_allow?: string[]
  socks_no_key?: string[]
  verbose?: boolean
}

export interface Provider {
  configured: boolean
  nodes: number
  updated: string
}

export type NodeProbeState = 'ok' | 'flaky' | 'down'

/** 单项延迟探测结果（TsuLab 双指标模式使用）。 */
export interface ProbeResult {
  ok: boolean
  ms: number | null
  timeout?: boolean
  error?: string | null
}

export interface NodeInfo {
  id?: string
  supported?: boolean
  method?: string
  measuring?: boolean
  timeout?: boolean
  error?: string | null
  protocol?: string
  reason?: string
  subscribed?: boolean
  name: string
  transport: string
  ok: boolean
  rtt_ms: number | null
  /** 最近一次 Ping（ICMP Echo）探测结果。 */
  ping?: ProbeResult | null
  /** 最近一次 URLTest（经节点访问 gstatic 204）探测结果。 */
  urltest?: ProbeResult | null
  /** 最近一次探测时间（毫秒时间戳）。 */
  probe_at?: number
  /** 前端会话内的探测状态：波动表示本轮 3 次均未测通但保留上次成功结果。 */
  probe?: NodeProbeState
  /** 波动节点最近一次成功的 RTT。 */
  last_rtt_ms?: number | null
}

export interface DnsPanel {
  saved: string
  active: string
  default: string
  domain?: string
  udp?: string
  tcp?: string
  ad?: string
  relay_ad?: string
  origin?: string
  relay?: string
}

// 内置分流组与自带的域名列表，与 deploy/groups.txt 保持一致。
export const GROUPS: { id: string; label: string; domains: string[] }[] = [
  {
    id: 'google',
    label: 'Google',
    domains: [
      'google.com',
      'googleapis.com',
      'gstatic.com',
      'googleusercontent.com',
      'google.co.jp',
      'google.com.hk',
      'google.co.uk',
      'google.com.tw',
      'google.ca',
      'google.de',
      'google.fr',
      'google.com.sg',
      'google.com.au',
      'googlemail.com',
      'gmail.com',
      'ggpht.com',
      'googledrive.com',
      'googlephotos.com',
      'android.com',
      'recaptcha.net',
    ],
  },
  {
    id: 'youtube',
    label: 'YouTube',
    domains: [
      'youtube.com',
      'youtu.be',
      'ytimg.com',
      'googlevideo.com',
      'youtube-nocookie.com',
      'youtubei.googleapis.com',
      'youtube.googleapis.com',
      'youtubeeducation.com',
      'youtubekids.com',
      'yt.be',
    ],
  },
  {
    id: 'telegram',
    label: 'Telegram',
    domains: [
      'telegram.org',
      'telegram.me',
      't.me',
      'telegram.dog',
      'telegram-cdn.org',
      'tdesktop.com',
      'telegra.ph',
      'telesco.pe',
    ],
  },
  {
    id: 'openai',
    label: 'OpenAI',
    domains: [
      'openai.com',
      'chatgpt.com',
      'oaistatic.com',
      'oaiusercontent.com',
      'sora.com',
      'chat.com',
    ],
  },
  {
    id: 'netflix',
    label: 'Netflix',
    domains: [
      'netflix.com',
      'netflix.net',
      'nflxvideo.net',
      'nflximg.net',
      'nflximg.com',
      'nflxext.com',
      'nflxso.net',
      'fast.com',
      'netflixdnstest0.com',
    ],
  },
  {
    id: 'github',
    label: 'GitHub',
    domains: [
      'github.com',
      'github.io',
      'githubassets.com',
      'githubusercontent.com',
      'github.dev',
      'githubapp.com',
      'githubcopilot.com',
      'ghcr.io',
      'githubstatus.com',
      'github.blog',
      'git.io',
    ],
  },
  {
    id: 'cn-ai',
    label: '国内AI',
    domains: [],
  },
  {
    id: 'ai',
    label: '国外AI',
    domains: [
      'anthropic.com',
      'claude.ai',
      'claude.com',
      'perplexity.ai',
      'mistral.ai',
      'poe.com',
      'grok.com',
      'x.ai',
      'huggingface.co',
    ],
  },
  {
    id: 'media',
    label: '流媒体',
    domains: [
      'disneyplus.com',
      'disney-plus.net',
      'bamgrid.com',
      'hulu.com',
      'max.com',
      'hbomax.com',
      'spotify.com',
      'scdn.co',
      'twitch.tv',
      'ttvnw.net',
    ],
  },
  {
    id: 'social',
    label: '社交',
    domains: [
      'x.com',
      'twitter.com',
      'twimg.com',
      'instagram.com',
      'cdninstagram.com',
      'facebook.com',
      'fbcdn.net',
      'whatsapp.com',
      'discord.com',
      'discord.gg',
      'reddit.com',
      'redd.it',
    ],
  },
  {
    id: 'games',
    label: '游戏',
    domains: [
      'steampowered.com',
      'steamcommunity.com',
      'steamstatic.com',
      'steamcontent.com',
      'epicgames.com',
      'unrealengine.com',
      'playstation.com',
      'xbox.com',
      'nintendo.com',
      'riotgames.com',
      'battle.net',
    ],
  },
]

const customLaneLabels: Record<string, string> = {}

export function setLaneLabels(labels?: Record<string, string>) {
  for (const key of Object.keys(customLaneLabels)) delete customLaneLabels[key]
  if (!labels) return
  for (const [id, label] of Object.entries(labels)) {
    if (typeof label === 'string' && label.trim()) customLaneLabels[id] = label.trim()
  }
}

export const groupLabel = (id: string) =>
  GROUPS.find((g) => g.id === id)?.label ?? customLaneLabels[id] ?? id

/** 是否为某个内置分流组自带的域名（suffix 规则）。 */
export function isBuiltinDomain(target: string, value: string): boolean {
  const g = GROUPS.find((x) => x.id === target)
  return !!g && g.domains.includes(value.toLowerCase())
}

export function validDomain(s: string): boolean {
  return /^(\*\.)?[\w-]+(\.[\w-]+)+$/.test(s)
}

export interface SaveResult {
  ok: boolean
  report?: string
  error?: string
  applyError?: string
  applying?: boolean
  /** 新建分流组后返回实际写入配置的 lane id（中文组名会生成稳定的 ASCII id）。 */
  id?: string
}

export function hasLatencyPair(node: NodeInfo): boolean {
  return node.ping != null || node.urltest != null
}

/** 是否可端到端使用：优先看 URLTest，其次 Ping，兼容单指标内核的 ok。 */
export function nodeUsable(node: NodeInfo): boolean {
  if (node.urltest) return node.urltest.ok
  if (node.ping) return node.ping.ok
  return node.ok
}

/** 用于排序/概览的主延迟：优先 URLTest，其次 Ping。 */
export function nodeLatencyMs(node: NodeInfo): number | null {
  if (node.urltest?.ok && node.urltest.ms != null) return node.urltest.ms
  if (node.ping?.ok && node.ping.ms != null) return node.ping.ms
  return node.rtt_ms
}
