import { useEffect, useState, type Dispatch, type ReactNode, type SetStateAction } from 'react'
import { ChevronRight, FlaskConical, Pencil, RotateCcw } from 'lucide-react'
import { ConfirmDialog } from '@/components/dialogs'
import { KernelManager } from '@/components/kernel-manager'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { ListCard, ListFoot, ListHead } from '@/components/ui/card'
import {
  Dialog,
  DialogBody,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog'
import { Input } from '@/components/ui/input'
import { Segmented } from '@/components/ui/segmented'
import { Skeleton } from '@/components/ui/skeleton'
import { Switch } from '@/components/ui/switch'
import { api, notify, useStore } from '@/lib/store'
import { cn } from '@/lib/utils'

interface EditState {
  field: string
  label: string
  value: string
  placeholder: string
  hint?: string
}

type Option = { value: string; label: string }

type AdvItem =
  | { kind: 'toggle'; field: string; label: string; hint: string }
  | { kind: 'text'; field: string; label: string; hint: string; placeholder: string; empty?: boolean }
  | { kind: 'choice'; field: string; label: string; hint: string; options: Option[] }

const TRANSPORT_OPTS: Option[] = [
  { value: 'udp', label: 'UDP' },
  { value: 'tcp', label: 'TCP' },
  { value: 'auto', label: '自动' },
  { value: 'faketcp', label: '伪装TCP' },
  { value: 'faketcp-auto', label: 'UDP→伪装TCP' },
]
const POLICY_OPTS: Option[] = [
  { value: 'auto', label: '自动' },
  { value: 'padup', label: '填充' },
  { value: 'split', label: '拆分' },
]
const OBFS_OPTS: Option[] = [
  { value: 'none', label: '无' },
  { value: 'tls', label: 'TLS' },
]
const LOOK_OPTS: Option[] = [
  { value: 'none', label: '无' },
  { value: 'quic', label: 'QUIC' },
  { value: 'tls', label: 'TLS' },
]
const IPV6_OPTS: Option[] = [
  { value: 'block', label: '阻断' },
  { value: 'direct', label: '直连' },
  { value: 'tunnel', label: '走隧道' },
]
const ROUTE_SPLIT_OPTS: Option[] = [
  { value: 'system', label: '系统路由' },
  { value: 'client', label: '客户端接管' },
]

/** 高级配置分组：键名与 yamabiko GET /config/fields 的字段一一对应。 */
const ADV_SECTIONS: { title: string; note: string; items: AdvItem[] }[] = [
  {
    title: '传输与线路',
    note: 'transport · paths · reorder · window · policy · calibrate · pmtu · keepalive',
    items: [
      {
        kind: 'choice',
        field: 'transport',
        label: '传输方式',
        hint: 'udp 默认；tcp 用 TLS 流穿过只放行 TCP 的网络；自动 = 先 UDP 失败回退 TCP；伪装TCP 给包加 TCP 头；UDP→伪装TCP = 先 UDP，不通再切',
        options: TRANSPORT_OPTS,
      },
      {
        kind: 'text',
        field: 'paths',
        label: '并发路径数',
        hint: '1–16 · 同一会话开多个源端口，各端自动挑丢包最少的路径；长距离丢包链路可试 4（仅 UDP）',
        placeholder: '1',
      },
      {
        kind: 'toggle',
        field: 'reorder',
        label: '乱序重排',
        hint: '还原乱序到达的包，避免隧道内 TCP 误判丢包而降速；单路实时 UDP 无 FEC 时可关',
      },
      {
        kind: 'text',
        field: 'reorder_hold',
        label: '乱序等待时长',
        hint: '如 40ms：丢失的包最多等待多久，超时后继续交付后续包；留空（-）用内核默认',
        placeholder: '40ms',
        empty: true,
      },
      {
        kind: 'text',
        field: 'reorder_depth',
        label: '乱序缓存深度',
        hint: '如 256：最多缓存多少个超前到达的包（内核会取 2 的幂）；留空（-）用内核默认',
        placeholder: '256',
        empty: true,
      },
      {
        kind: 'text',
        field: 'window',
        label: '丢包窗口规避',
        hint: '部分中间盒会静默丢弃固定长度区间的 UDP 包：auto 自动校准，或填 IP 总长度区间 LO-HI（如 1200-1300）',
        placeholder: 'auto',
      },
      {
        kind: 'text',
        field: 'conn_window',
        label: '连接窗口',
        hint: '下载可领先已读数据的总量，如 32M（后缀 k/M/G）；留空（-）用内核默认',
        placeholder: '32M',
        empty: true,
      },
      {
        kind: 'choice',
        field: 'policy',
        label: '窗口规避策略',
        hint: 'auto 自动选择；padup 填充到区间之外；split 拆成两个包',
        options: POLICY_OPTS,
      },
      {
        kind: 'toggle',
        field: 'calibrate',
        label: '自动校准丢包窗口',
        hint: '启动后发试探包，逐字节探测出被丢弃的长度区间',
      },
      {
        kind: 'toggle',
        field: 'pmtu',
        label: '路径 MTU 探测',
        hint: '自动发现路径可承载的最大包长，避免大包被静默丢弃',
      },
      {
        kind: 'text',
        field: 'keepalive',
        label: '保活间隔',
        hint: '会话空闲时的心跳周期，如 15s、30s',
        placeholder: '15s',
      },
      {
        kind: 'text',
        field: 'hop',
        label: '会话轮换',
        hint: '如 10m：每隔这段时间换新源端口重握手；留空（-）关闭',
        placeholder: '留空关闭',
        empty: true,
      },
      {
        kind: 'text',
        field: 'tcp_sni',
        label: 'TLS SNI',
        hint: '仅传输方式为 TCP 时生效：TLS 握手里带的主机名',
        placeholder: 'www.example.com',
        empty: true,
      },
      {
        kind: 'toggle',
        field: 'tcp_insecure',
        label: '跳过证书校验',
        hint: '服务端用自签证书时的回退选项，会降低安全性',
      },
      {
        kind: 'text',
        field: 'max_rate',
        label: '上行限速',
        hint: '本机带宽上限，如 30M、500K（后缀 k/M/G）；流模式发送不超过此速率，留空不限',
        placeholder: '30M',
        empty: true,
      },
    ],
  },
  {
    title: '丢包修复（FEC）',
    note: 'fec.gen · fec.min · fec.target · fec.harq（开关在基础配置）',
    items: [
      {
        kind: 'text',
        field: 'fec_gen',
        label: '组大小',
        hint: '2–64 · 每组数据包个数，越大修复能力越强、延迟越高',
        placeholder: '16',
      },
      {
        kind: 'text',
        field: 'fec_min',
        label: '最少修复包',
        hint: '0–64 · 每组至少附带的修复包数',
        placeholder: '1',
      },
      {
        kind: 'text',
        field: 'fec_target',
        label: '残留丢包目标',
        hint: '0–1 · 本端接收的残余丢包预算，越小修复包越多，如 0.001',
        placeholder: '0.001',
      },
      {
        kind: 'toggle',
        field: 'fec_harq',
        label: '重传修复（HARQ）',
        hint: 'FEC 补不回来时向对端要新的修复包，而不是等重传',
      },
    ],
  },
  {
    title: '拥塞控制（实验）',
    note: 'cc.enabled',
    items: [
      {
        kind: 'toggle',
        field: 'cc_enabled',
        label: '延迟拥塞控制',
        hint: '基于延迟的 Copa 算法，两端都开启才生效；默认关闭',
      },
    ],
  },
  {
    title: '伪装与外观',
    note: 'obfs.enabled · obfs.prefix · look · look-name',
    items: [
      {
        kind: 'toggle',
        field: 'obfs_enabled',
        label: '请求混淆',
        hint: '包内不留固定字节；公网服务端要求两端一致开启',
      },
      {
        kind: 'choice',
        field: 'obfs_prefix',
        label: '混淆前缀',
        hint: 'none 不加前缀；tls 让每个数据报以 TLS 记录头开头',
        options: OBFS_OPTS,
      },
      {
        kind: 'choice',
        field: 'look',
        label: '伪装外观',
        hint: 'quic：按 Chrome 的 HTTP/3 握手向伪装站点打开会话（UDP）；tls：用 Chrome 的 TLS ClientHello（TCP 或伪装TCP）',
        options: LOOK_OPTS,
      },
      {
        kind: 'text',
        field: 'look_name',
        label: '伪装站点名',
        hint: 'look 为 QUIC / TLS 时对外表现的站点，须与服务端 -look-site 一致',
        placeholder: 'www.example.org',
        empty: true,
      },
    ],
  },
  {
    title: '隧道与路由',
    note: 'tun-addr · tun · route.domestic · route.ipv6 · route.split · route.refresh',
    items: [
      {
        kind: 'text',
        field: 'tun_addr',
        label: 'TUN 地址',
        hint: '本机隧道内地址，如 10.9.0.2/24；走 IPv6 时逗号追加 fd09::2/64',
        placeholder: '10.9.0.2/24',
      },
      {
        kind: 'text',
        field: 'tun',
        label: 'TUN 设备名',
        hint: 'Linux / Windows 适配器名，1–15 位字母、数字、-、_',
        placeholder: 'yamabiko0',
      },
      {
        kind: 'text',
        field: 'domestic',
        label: '本国直连国家码',
        hint: '两位小写国家码（cn、jp…）：该国注册网段不走隧道；none 不保留任何国家',
        placeholder: 'cn',
      },
      {
        kind: 'choice',
        field: 'route_ipv6',
        label: 'IPv6 路由',
        hint: '阻断：隧道开启时拒绝 IPv6，应用回退 IPv4（默认）；直连：交给物理网卡；走隧道：需 TUN 地址带 IPv6',
        options: IPV6_OPTS,
      },
      {
        kind: 'choice',
        field: 'route_split',
        label: '适配器接管方式',
        hint: 'system：由系统路由表接管（默认）；client：由本机客户端自行接管',
        options: ROUTE_SPLIT_OPTS,
      },
      {
        kind: 'text',
        field: 'route_refresh',
        label: '远程列表刷新',
        hint: 'list,https://… 规则缓存多久重新拉取，如 24h；0s 只拉一次；留空（-）用内核默认',
        placeholder: '24h',
        empty: true,
      },
    ],
  },
  {
    title: '域名分流',
    note: 'names.enabled · names.auto · names.remember · names.domestic / probe / subnet · names.serve-stale',
    items: [
      {
        kind: 'toggle',
        field: 'names_enabled',
        label: '域名智能分流',
        hint: '读取 TUN 上的 DNS 问题，按规则或探测结果决定域名走隧道还是直连',
      },
      {
        kind: 'toggle',
        field: 'names_auto',
        label: '自动探测判定',
        hint: '无规则命中的域名经隧道探测：国内客户端会解析到什么地址，据此归类',
      },
      {
        kind: 'toggle',
        field: 'names_remember',
        label: '记住探测结果',
        hint: '跨重启保留探测结论（按当前账户加密保存）；关闭会删除已保存记录',
      },
      {
        kind: 'text',
        field: 'names_domestic',
        label: '国内解析器',
        hint: '直连域名询问的解析器，逗号分隔；每项为 IPv4 或 https:// 开头的 DoH 地址',
        placeholder: '223.5.5.5, 119.29.29.29',
        empty: true,
      },
      {
        kind: 'text',
        field: 'names_probe',
        label: '隧道探测解析器',
        hint: '经隧道询问的解析器，须支持 client-subnet 选项；DoH 须写成 IP 地址',
        placeholder: '8.8.8.8, 8.8.4.4',
        empty: true,
      },
      {
        kind: 'text',
        field: 'names_subnet',
        label: '探测目标网段',
        hint: '探测时声明的国内来源网段，IPv4 /16–/24；留空（-）取本国国家码的网段',
        placeholder: '101.80.0.0/24',
        empty: true,
      },
      {
        kind: 'text',
        field: 'names_serve_stale',
        label: '过期缓存应答',
        hint: '隧道内域名答案过期后仍可沿用的时长，如 1h；0s 不保留；留空（-）用默认',
        placeholder: '1h',
        empty: true,
      },
    ],
  },
  {
    title: '流模式与应用分流',
    note: 'streams.tcp · streams.udp · apps.smart-dns',
    items: [
      {
        kind: 'toggle',
        field: 'streams_tcp',
        label: 'TCP 流模式',
        hint: '需服务端以 -streams 启动：TCP 连接在两端分别终结，只由流层重传，避免两层重传叠加',
      },
      {
        kind: 'toggle',
        field: 'streams_udp',
        label: 'UDP 也走流',
        hint: '默认关：流上的数据报只发一次、丢了不走 FEC；对丢包敏感的 UDP 保持关闭',
      },
      {
        kind: 'text',
        field: 'apps_smart_dns',
        label: '智能分流 DNS',
        hint: 'apps.smart 桶里的应用经隧道使用的解析器（IPv4），如 1.1.1.1',
        placeholder: '1.1.1.1',
      },
    ],
  },
  {
    title: '进程与接口',
    note: 'socks-listen · socks.allow · socks.no-key · control · metrics · verbose',
    items: [
      {
        kind: 'text',
        field: 'socks_listen',
        label: '本地代理监听',
        hint: '如 127.0.0.1:1080：设置后改为 SOCKS5 + HTTP 代理模式，不建 TUN、无需管理员；留空（-）用 TUN',
        placeholder: '127.0.0.1:1080',
        empty: true,
      },
      {
        kind: 'text',
        field: 'socks_allow',
        label: '代理允许网段',
        hint: '逗号分隔的网段，如 100.64.0.0/10：额外允许使用代理的网络（私网以外需要密钥）；留空（-）不额外允许',
        placeholder: '100.64.0.0/10',
        empty: true,
      },
      {
        kind: 'text',
        field: 'socks_no_key',
        label: '免密钥设备',
        hint: '逗号分隔的地址，如 192.168.1.50：无需代理密码即可连接的设备；留空（-）无',
        placeholder: '192.168.1.50',
        empty: true,
      },
      {
        kind: 'text',
        field: 'control',
        label: '内核控制接口',
        hint: '本机控制 API 地址（/status /switch /config…），只应监听回环',
        placeholder: '127.0.0.1:9301',
      },
      {
        kind: 'text',
        field: 'metrics',
        label: '指标接口',
        hint: 'Prometheus /metrics 监听地址，如 127.0.0.1:9302；留空（-）关闭',
        placeholder: '127.0.0.1:9302',
        empty: true,
      },
      {
        kind: 'toggle',
        field: 'verbose',
        label: '详细日志',
        hint: '输出更详细的调试日志，排查问题时开启',
      },
    ],
  },
]

/** 高级项的内核默认值，用于识别非默认配置并补齐折叠态摘要。 */
const ADV_DEFAULTS: Record<string, string | number | boolean | string[]> = {
  transport: 'udp',
  tcp_sni: '',
  tcp_insecure: false,
  max_rate: '',
  socks_listen: '',
  window: 'auto',
  policy: 'auto',
  calibrate: true,
  pmtu: true,
  keepalive: '15s',
  hop: '',
  reorder: true,
  reorder_hold: '',
  reorder_depth: '',
  conn_window: '',
  paths: 1,
  fec_gen: 16,
  fec_min: 1,
  fec_target: 0.001,
  fec_harq: true,
  cc_enabled: false,
  obfs_enabled: true,
  obfs_prefix: 'tls',
  look: 'none',
  look_name: '',
  domestic: 'cn',
  route_ipv6: 'block',
  route_split: 'system',
  route_refresh: '24h',
  names_enabled: true,
  names_auto: true,
  names_remember: true,
  names_domestic: ['223.5.5.5', '119.29.29.29'],
  names_probe: ['8.8.8.8', '8.8.4.4'],
  names_subnet: '101.80.0.0/24',
  names_serve_stale: '1h',
  streams_tcp: true,
  streams_udp: false,
  apps_smart_dns: '1.1.1.1',
  control: '127.0.0.1:9301',
  metrics: '',
  socks_allow: [],
  socks_no_key: [],
  verbose: false,
}

/** 由部署环境决定、不参与非默认项统计的字段。 */
const ADV_IGNORE = new Set(['control'])

const onOff = (b: boolean) => (b ? '开' : '关')
const ipv6Label = (v: string) => (v === 'direct' ? '直连' : v === 'tunnel' ? '走隧道' : '阻断')

export type SettingsDraft = Record<string, string | boolean>

function SettingRow({
  label,
  hint,
  children,
  className,
}: {
  label: string
  hint?: ReactNode
  children: ReactNode
  className?: string
}) {
  return (
    <div className={cn('flex flex-wrap items-center gap-x-3 gap-y-2 border-b border-line-2 px-3.5 py-2.5 last:border-b-0', className)}>
      <div className="min-w-0 flex-1 basis-[240px]">
        <div className="text-[12.5px] font-medium text-fg-2">{label}</div>
        {hint && <div className="mt-0.5 text-[11.5px] leading-relaxed text-muted-foreground">{hint}</div>}
      </div>
      <div className="flex max-w-full flex-none flex-wrap items-center justify-end gap-1.5">{children}</div>
    </div>
  )
}

export function Settings({ gatewayMode, draft, setDraft }: {
  gatewayMode: boolean
  draft: SettingsDraft
  setDraft: Dispatch<SetStateAction<SettingsDraft>>
}) {
  const {
    fields,
    status,
    pilot,
    errors,
    intervalSec,
    setIntervalSec,
    runBusy,
    refresh,
    savedEdits,
    acceptSavedEdits,
    pendingChanges,
    restartNeedsAdmin,
    busy,
    gatewayTools,
    dns,
    setDns,
    dnsBusy,
    setDnsBusy,
  } = useStore()
  const [edit, setEdit] = useState<EditState | null>(null)
  const [input, setInput] = useState('')
  const [error, setError] = useState('')
  const [restore, setRestore] = useState(false)
  const [compare, setCompare] = useState('')
  const [advOpen, setAdvOpen] = useState(() => {
    try {
      return sessionStorage.getItem('tsu.settings.advanced') === '1'
    } catch {
      return false
    }
  })

  const toggleAdvanced = () => {
    setAdvOpen((v) => {
      const next = !v
      try {
        sessionStorage.setItem('tsu.settings.advanced', next ? '1' : '0')
      } catch {
        /* ignore */
      }
      return next
    })
  }

  // 进入设置页或内核实例变更后重新读取运行中的 DNS 上游。
  useEffect(() => {
    if (!gatewayMode || !gatewayTools) return
    let cancelled = false
    setDnsBusy(true)
    api
      .dnsRead()
      .then((d) => !cancelled && setDns(d))
      .catch((e) => !cancelled && notify('操作失败', e instanceof Error ? e.message : undefined, 'error'))
      .finally(() => !cancelled && setDnsBusy(false))
    return () => {
      cancelled = true
    }
  }, [gatewayMode, gatewayTools, status?.runtime, setDns, setDnsBusy])

  if (!fields)
    return (
      <div className="animate-page-in mx-auto flex w-full max-w-[860px] flex-col gap-3">
        <KernelManager disabled={busy || Object.keys(draft).length > 0} />
        {errors.fields ? (
          <div className="flex items-center justify-between gap-3 rounded-xl border border-line bg-amber-soft px-3.5 py-2.5 text-xs text-amber">
            <span>配置读取失败：{errors.fields}</span>
            <Button size="sm" variant="secondary" onClick={() => void refresh(['fields'])}>重试</Button>
          </div>
        ) : (
          <ListCard>
            {Array.from({ length: 6 }, (_, i) => (
              <div key={i} className="flex items-center gap-3 border-b border-line-2 px-3.5 py-3 last:border-b-0">
                <div className="flex-1 space-y-1.5">
                  <Skeleton className="h-3 w-24" />
                  <Skeleton className="h-2.5 w-48" />
                </div>
                <Skeleton className="h-5 w-16" />
              </div>
            ))}
          </ListCard>
        )}
      </div>
    )

  const raw = fields as unknown as Record<string, unknown>
  // /config/fields 对缺省项会省略键（omitempty）；空值/缺键按内核默认值补齐后再展示与比较。
  const savedValue = (key: string): unknown => {
    const value = raw[key]
    const fallback = key in ADV_DEFAULTS ? ADV_DEFAULTS[key] : undefined
    if (value === undefined || value === null || value === '') {
      if (fallback !== undefined) return fallback
    }
    if (Array.isArray(value) && value.length === 0 && Array.isArray(fallback) && fallback.length > 0) {
      return fallback
    }
    return value
  }

  const advValue = (key: string) => draft[key] ?? savedEdits[key] ?? savedValue(key)
  const stagedFields = Object.entries(draft).map(([field, value]) => ({ field, value }))
  const savedSettingsStatus = pendingChanges.includes('设置') ? '已保存 · 待应用' : '保存后自动应用'

  const stage = (field: string, value: string | boolean) => {
    if (busy) return
    const saved = savedEdits[field] ?? savedValue(field)
    let original: string | boolean
    if (typeof value === 'boolean') {
      original = Boolean(saved)
    } else {
      original = Array.isArray(saved) ? saved.join(', ') : String(saved ?? '')
    }
    setDraft((previous) => {
      const next = { ...previous }
      if (value === original) delete next[field]
      else next[field] = value
      return next
    })
  }

  const saveSettings = async () => {
    try {
      const result = await runBusy(() => api.saveFields(stagedFields))
      if (!result.ok) return notify('保存失败', result.error, 'error')
      acceptSavedEdits(stagedFields)
      setDraft({})
      void refresh(['fields', 'status'])
      if (!result.applyError) {
        notify(result.applying ? '设置已保存，等待内核重新加载' : '设置已保存', undefined, 'success')
      }
    } catch (e) {
      notify('保存失败', e instanceof Error ? e.message : undefined, 'error')
    }
  }

  const openEdit = (field: string, label: string, placeholder: string, hint?: string) => {
    const v = advValue(field)
    const text = Array.isArray(v) ? v.join(', ') : String(v ?? '')
    setEdit({ field, label, placeholder, hint, value: text })
    setInput(text)
    setError('')
  }

  const saveUpstream = (addr: string) => runBusy(async () => {
    const result = await api.dnsSave(addr)
    setDns(result)
    if (!result.applyError) notify('DNS 上游已保存', undefined, 'success')
  })

  const openUpstream = () => {
    if (!dns) return
    setEdit({ field: '__upstream__', label: '过滤 DNS 上游', value: dns.saved, placeholder: 'IPv4[:端口]' })
    setInput(dns.saved)
    setError('')
  }

  const runDns = async (fn: () => Promise<api.DnsPanel>) => {
    setDnsBusy(true)
    try {
      setDns(await fn())
      return true
    } catch (e) {
      notify('操作失败', e instanceof Error ? e.message : undefined, 'error')
      return false
    } finally {
      setDnsBusy(false)
    }
  }

  const submitEdit = async () => {
    if (!edit || busy) return
    if (edit.field === '__upstream__') {
      try {
        await saveUpstream(input.trim())
      } catch (e) {
        setError(e instanceof Error ? e.message : '保存失败')
        return
      }
    } else {
      stage(edit.field, input.trim())
    }
    setEdit(null)
  }

  const doCompare = async () => {
    const d = compare.trim()
    if (!d) return
    await runDns(() => api.dnsTest(d))
  }

  const pendingDns = dns && dns.active !== dns.saved
  const advTotal = ADV_SECTIONS.reduce((n, s) => n + s.items.length, 0)
  const advChanged = Object.keys(ADV_DEFAULTS).filter(
    (k) => !ADV_IGNORE.has(k) && JSON.stringify(savedEdits[k] ?? savedValue(k)) !== JSON.stringify(ADV_DEFAULTS[k]),
  )
  const advSummary = [
    `transport=${advValue('transport')}`,
    `paths=${advValue('paths')}`,
    `reorder=${onOff(Boolean(advValue('reorder')))}`,
    `fec=${advValue('fec_enabled') ? `开 (${advValue('fec_gen')}/${advValue('fec_min')}/${advValue('fec_target')})` : '关'}`,
    `obfs=${advValue('obfs_enabled') ? advValue('obfs_prefix') : '关'}${advValue('look') !== 'none' ? ` · look=${advValue('look')}` : ''}`,
    `route.ipv6=${advValue('route_ipv6')}`,
    `domestic=${advValue('domestic')}`,
    `names=${onOff(Boolean(advValue('names_enabled')))}${advValue('names_auto') ? '+探测' : ''}`,
    `streams.tcp=${onOff(Boolean(advValue('streams_tcp')))}`,
    `socks=${advValue('socks_listen') || '关'}`,
  ].join(' · ')

  const renderAdvItem = (item: AdvItem) => {
    const val = advValue(item.field)
    if (item.kind === 'toggle') {
      return (
        <SettingRow key={item.field} label={item.label} hint={item.hint}>
          <Switch aria-label={item.label} checked={Boolean(val)} disabled={busy} onCheckedChange={(v) => stage(item.field, v)} />
        </SettingRow>
      )
    }
    if (item.kind === 'choice') {
      return (
        <SettingRow key={item.field} label={item.label} hint={item.hint}>
          <Segmented
            ariaLabel={item.label}
            size="sm"
            value={String(val ?? '')}
            options={item.options}
            onChange={(v) => stage(item.field, v)}
          />
        </SettingRow>
      )
    }
    const display = Array.isArray(val) ? val.join(', ') : String(val ?? '')
    const empty = display.trim() === ''
    return (
      <SettingRow key={item.field} label={item.label} hint={item.hint}>
        <span className={cn('max-w-[220px] truncate font-mono text-xs', empty ? 'text-faint' : 'text-fg-2')}>
          {empty ? (item.empty ? '未设置' : '（空）') : display}
        </span>
        <Button size="sm" variant="outline" onClick={() => openEdit(item.field, item.label, item.placeholder, item.hint)}>
          <Pencil className="size-3" /> 修改
        </Button>
      </SettingRow>
    )
  }

  return (
    <div className="animate-page-in mx-auto flex w-full max-w-[860px] flex-col gap-3">
      <div className="sticky top-0 z-20 flex flex-wrap items-center gap-x-2.5 gap-y-2 rounded-xl border border-line bg-card px-3.5 py-2.5 shadow-[0_6px_20px_rgba(0,0,0,.06)] dark:shadow-[0_8px_24px_rgba(0,0,0,.28)]">
        <p className="min-w-0 flex-1 text-[12.5px] text-muted-foreground">
          {stagedFields.length ? `${stagedFields.length} 项未保存修改` : savedSettingsStatus}
          {restartNeedsAdmin && <span className="ml-2 text-amber">· 重新加载 TUN 配置需要 Windows 管理员授权</span>}
        </p>
        {stagedFields.length > 0 && (
          <Button size="sm" variant="outline" disabled={busy} onClick={() => setDraft({})}>取消修改</Button>
        )}
        <Button size="sm" variant="default" disabled={busy || stagedFields.length === 0} onClick={() => void saveSettings()}>
          {busy ? '操作中…' : '保存并生效'}
        </Button>
      </div>

      <KernelManager disabled={busy || stagedFields.length > 0} />
      {pilot ? (
        <ListCard>
          <ListHead>{status?.tun ? 'TsuLab TUN 配置' : 'TsuLab 代理配置'}</ListHead>
          {ADV_SECTIONS.flatMap((section) => section.items).filter((item) =>
            item.field === 'socks_listen' || (status?.tun && ['tun_addr', 'route_ipv6', 'names_enabled', 'names_auto'].includes(item.field))
          ).map(renderAdvItem)}
          {status?.tun && (
            <>
              <SettingRow label="TUN MTU" hint="TUN 网卡 MTU，范围 576–9000">
                <span className="font-mono text-xs text-fg-2">{String(advValue('tun_mtu') ?? '—')}</span>
                <Button size="sm" variant="outline" onClick={() => openEdit('tun_mtu', 'TUN MTU', '576–9000')}>
                  <Pencil className="size-3" /> 修改
                </Button>
              </SettingRow>
              <SettingRow label="内核 DNS" hint="逗号分隔 IPv4；输入 - 清空">
                <span className={cn('max-w-[210px] truncate font-mono text-xs', (draft.dns ?? savedEdits.dns ?? fields.dns.join(', ')) ? 'text-fg-2' : 'text-faint')}>
                  {(draft.dns ?? savedEdits.dns ?? fields.dns.join(', ')) || '自动'}
                </span>
                <Button size="sm" variant="outline" onClick={() => openEdit('dns', '内核 DNS', '逗号分隔 IPv4，- 清空')}>
                  <Pencil className="size-3" /> 修改
                </Button>
              </SettingRow>
            </>
          )}
        </ListCard>
      ) : <>
      <ListCard>
            <ListHead>
              基础配置 · 内核与网络
              <span className="ml-auto text-[11.5px] font-normal text-muted-foreground">MTU / FEC / DNS / 应用分流</span>
            </ListHead>
            <SettingRow label="TUN 设备" hint={`地址 ${fields.tun_addr}`}>
              <span className="font-mono text-xs text-fg-2">{fields.tun}</span>
              <Badge plain>只读</Badge>
            </SettingRow>
            <SettingRow label="IPv6 路由" hint="可在「高级配置 › 隧道与路由」修改">
              <Badge plain variant={fields.route_ipv6 === 'block' ? 'muted' : 'green'}>{ipv6Label(fields.route_ipv6)}</Badge>
            </SettingRow>
            <SettingRow label="MTU" hint="隧道外最大包长，范围 576–9000">
              <span className="font-mono text-xs text-fg-2">{String(advValue('mtu'))}</span>
              <Button size="sm" variant="outline" onClick={() => openEdit('mtu', 'MTU', '576–9000')}>
                <Pencil className="size-3" /> 修改
              </Button>
            </SettingRow>
            <SettingRow label="TUN MTU" hint="TUN 网卡 MTU，范围 576–9000">
              <span className="font-mono text-xs text-fg-2">{String(advValue('tun_mtu'))}</span>
              <Button size="sm" variant="outline" onClick={() => openEdit('tun_mtu', 'TUN MTU', '576–9000')}>
                <Pencil className="size-3" /> 修改
              </Button>
            </SettingRow>
            <SettingRow label="FEC 前向纠错" hint="弱网环境下用修复包重建丢失的数据包；细项在高级配置">
              <Switch aria-label="FEC 前向纠错" checked={Boolean(advValue('fec_enabled'))} disabled={busy} onCheckedChange={(v) => stage('fec_enabled', v)} />
            </SettingRow>
            <SettingRow label="内核 DNS" hint="逗号分隔 IPv4；输入 - 清空">
              <span className="max-w-[210px] truncate font-mono text-xs text-fg-2">{(draft.dns ?? savedEdits.dns ?? fields.dns.join(', ')) || '（空）'}</span>
              <Button size="sm" variant="outline" onClick={() => openEdit('dns', '内核 DNS', '逗号分隔 IPv4，- 清空')}>
                <Pencil className="size-3" /> 修改
              </Button>
            </SettingRow>
            <SettingRow label="应用分流" hint="识别本机进程；不能识别手机里的应用">
              <Switch aria-label="应用分流" checked={Boolean(advValue('apps_enabled'))} disabled={busy} onCheckedChange={(v) => stage('apps_enabled', v)} />
            </SettingRow>
          </ListCard>

          {gatewayMode && (
            <ListCard>
              <ListHead>
                基础配置 · 网关
                <span className="ml-auto text-[11.5px] font-normal text-muted-foreground">局域网设备共用此主机的分流</span>
              </ListHead>
              <SettingRow label="网关接管" hint="允许选定设备使用此主机的分流">
                <Switch aria-label="网关接管" checked={Boolean(advValue('gateway_enabled'))} disabled={busy} onCheckedChange={(v) => stage('gateway_enabled', v)} />
              </SettingRow>
              <SettingRow label="LAN 网段">
                <span className="font-mono text-xs text-fg-2">{fields.gateway_lan.join(', ') || '—'}</span>
                <Badge plain>只读</Badge>
              </SettingRow>
            </ListCard>
          )}

          {gatewayMode && gatewayTools && (
            <ListCard>
              <ListHead>
                过滤 DNS
                <span className="ml-auto flex items-center gap-2 text-[11.5px] font-normal text-muted-foreground">
                  {pendingDns && <Badge plain variant="amber"><span className="size-1.5 animate-pulse-dot rounded-full bg-amber" /> 待应用</Badge>}
                  {pendingDns ? '上游已保存，等待应用' : '上游与诊断'}
                </span>
              </ListHead>

              {dnsBusy && !dns ? (
                <div className="space-y-2 px-3.5 py-3.5">
                  <Skeleton className="h-3 w-3/5" />
                  <Skeleton className="h-3 w-2/5" />
                </div>
              ) : dns ? (
                <>
                  <SettingRow label="已保存上游">
                    <span className="break-all font-mono text-xs text-fg-2">{dns.saved}</span>
                    <Button size="sm" variant="outline" onClick={openUpstream}>
                      <Pencil className="size-3" /> 修改
                    </Button>
                    <Button size="sm" variant="outline" onClick={() => setRestore(true)}>
                      <RotateCcw className="size-3" /> 恢复默认
                    </Button>
                  </SettingRow>
                  <SettingRow label="运行中上游">
                    <span className="truncate font-mono text-xs text-muted-foreground">{dns.active}</span>
                  </SettingRow>
                  <div className="border-b border-line-2 px-3.5 py-3">
                    <div className="flex flex-wrap items-center gap-1.5">
                      <span className="mr-1 text-[12.5px] font-medium text-fg-2">解析诊断</span>
                      <Button size="sm" variant="outline" disabled={dnsBusy} onClick={() => void runDns(() => api.dnsTest('www.example.org'))}>
                        <FlaskConical className="size-3" /> {dnsBusy ? '检测中…' : '运行检测'}
                      </Button>
                      <Input
                        value={compare}
                        onChange={(e) => setCompare(e.target.value)}
                        onKeyDown={(e) => e.key === 'Enter' && void doCompare()}
                        placeholder="对比解析域名，回车执行"
                        className="h-8 min-w-[140px] flex-1 text-xs"
                      />
                    </div>
                  </div>

                  {dns.domain && (
                    <div className="px-3.5 py-3">
                      <div className="rounded-[10px] border border-line-2 bg-card-2 p-3">
                        <div className="mb-2 flex items-center gap-2 text-[11px]">
                          <span className="font-medium text-fg-2">A 记录</span>
                          <span className="font-mono text-faint">{dns.domain}</span>
                        </div>
                        <div className="grid grid-cols-2 gap-x-5 gap-y-2 sm:grid-cols-3">
                          {(
                            [
                              ['UDP', dns.udp],
                              ['TCP', dns.tcp],
                              ['上游 广告', dns.ad],
                              ['中继 广告', dns.relay_ad],
                              ['上游 A', dns.origin],
                              ['中继 A', dns.relay],
                            ] as const
                          ).map(([k, v]) => (
                            <div key={k} className="min-w-0">
                              <div className="text-[10.5px] text-muted-foreground">{k}</div>
                              <div className="truncate font-mono text-xs text-fg-2">{v ?? '—'}</div>
                            </div>
                          ))}
                        </div>
                      </div>
                    </div>
                  )}
                </>
              ) : (
                <ListFoot>无法读取宿主机过滤 DNS 配置</ListFoot>
              )}
            </ListCard>
      )}

      {/* 高级配置：默认收起，点击展开 */}
      <ListCard>
        <button
          type="button"
          aria-expanded={advOpen}
          aria-controls="advanced-settings"
          onClick={toggleAdvanced}
          className="flex min-h-[46px] w-full items-center gap-2 px-3.5 text-left outline-none transition-colors hover:bg-card-2 focus-visible:ring-2 focus-visible:ring-ring/50"
        >
          <ChevronRight className={cn('size-4 shrink-0 text-muted-foreground transition-transform duration-200', advOpen && 'rotate-90')} />
          <h2 className="shrink-0 text-[13px] font-semibold">高级配置</h2>
          <span className="hidden truncate text-[11.5px] text-muted-foreground md:inline">
            传输 · 丢包修复 · 拥塞控制 · 伪装 · 隧道与路由 · 域名分流 · 流模式 · 接口 · {advTotal} 项
          </span>
          {advChanged.length > 0 && (
            <Badge plain variant="accent" className="ml-auto shrink-0">{advChanged.length} 项非默认</Badge>
          )}
          <span className={cn('shrink-0 text-[11.5px] text-muted-foreground', advChanged.length === 0 && 'ml-auto')}>
            {advOpen ? '收起' : '展开'}
          </span>
        </button>

        {!advOpen && (
          <div className="border-t border-line-2 px-3.5 py-2">
            <p className="truncate font-mono text-[11px] text-muted-foreground" title={advSummary}>{advSummary}</p>
          </div>
        )}

        {advOpen && (
          <div id="advanced-settings" className="border-t border-line-2">
            <div className="flex flex-wrap items-center gap-x-3 gap-y-1 bg-card-2 px-3.5 py-2 text-[11.5px] text-muted-foreground">
              <span>修改完成后，点击页面顶部的「保存并生效」统一提交。</span>
              {advChanged.length > 0 && <span className="text-primary">已保存的非默认项 {advChanged.join('、')}</span>}
            </div>
            {ADV_SECTIONS.map((sec) => (
              <section key={sec.title} className="border-t border-line-2 first-of-type:border-t-0">
                <div className="flex flex-wrap items-baseline gap-x-2 px-3.5 pb-1 pt-3">
                  <h3 className="text-xs font-semibold text-fg-2">{sec.title}</h3>
                  <span className="truncate font-mono text-[10.5px] text-faint">{sec.note}</span>
                </div>
                <div>
                  {sec.items.map(renderAdvItem)}
                </div>
              </section>
            ))}
          </div>
        )}
      </ListCard>

      </>}

      <ListCard>
        <ListHead>
          常规
          <span className="ml-auto text-[11.5px] font-normal text-muted-foreground">仅本次会话生效</span>
        </ListHead>
        <div className="px-3.5 py-3">
          <div className="mb-2 flex items-center justify-between text-[12.5px]">
            <span className="font-medium text-fg-2">刷新间隔</span>
            <span className="font-mono text-xs text-primary">{intervalSec} s</span>
          </div>
          <input
            type="range"
            aria-label="刷新间隔"
            min={1}
            max={10}
            step={1}
            value={intervalSec}
            onChange={(e) => setIntervalSec(Number(e.target.value))}
            className="h-1.5 w-full cursor-pointer accent-[var(--accent)]"
          />
          <div className="mt-1 flex justify-between font-mono text-[10.5px] text-faint">
            <span>1s</span><span>10s</span>
          </div>
          <p className="mt-1.5 text-[11.5px] text-muted-foreground">连接页每秒刷新，页面隐藏时暂停</p>
        </div>
      </ListCard>

      <Dialog open={edit != null} onOpenChange={(v) => { if (!v && !busy) setEdit(null) }}>
        <DialogContent>
          <DialogHeader>
            <DialogTitle>修改 {edit?.label}</DialogTitle>
            <DialogDescription>
              {edit?.hint ? `${edit.hint} · ` : ''}
              {edit?.placeholder} · {edit?.field === '__upstream__' ? '保存后自动加载上游' : '确认后加入待保存修改'}
            </DialogDescription>
          </DialogHeader>
          <DialogBody>
            <form
              onSubmit={(e) => {
                e.preventDefault()
                void submitEdit()
              }}
            >
              <Input
                value={input}
                onChange={(e) => setInput(e.target.value)}
                placeholder={edit?.placeholder}
                className="font-mono text-xs"
                autoComplete="off"
                autoFocus
              />
              {error && <p className="mt-1.5 text-[11.5px] text-destructive">{error}</p>}
            </form>
          </DialogBody>
          <DialogFooter>
            <Button variant="secondary" disabled={busy} onClick={() => setEdit(null)}>取消</Button>
            <Button variant="default" disabled={busy} onClick={() => void submitEdit()}>
              {edit?.field === '__upstream__' ? '保存并生效' : '确认修改'}
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>

      <ConfirmDialog
        open={restore}
        onOpenChange={setRestore}
        title="恢复默认上游"
        description="将恢复为本机 AdGuard Home，并自动重启加载配置。"
        confirmLabel="恢复默认"
        danger
        onConfirm={async () => {
          try {
            await saveUpstream('default')
            setRestore(false)
            return true
          } catch (e) {
            notify('恢复失败', e instanceof Error ? e.message : undefined, 'error')
            return false
          }
        }}
      />
    </div>
  )
}