import {
  useEffect,
  useMemo,
  useRef,
  useState,
  type FormEvent,
  type KeyboardEvent as ReactKeyboardEvent,
  type PointerEvent as ReactPointerEvent,
  type RefObject,
} from 'react'
import { ArrowUpDown, ChevronDown, ChevronRight, ChevronUp, GripVertical, Pencil, Plus, Search, Trash2, X } from 'lucide-react'
import { ConfirmDialog, NodeLatencyPair, NodePicker, Rtt } from '@/components/dialogs'
import { Dot, PageHead, PillSelect } from '@/components/chrome'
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
import { Switch } from '@/components/ui/switch'
import { api, notify, useStore } from '@/lib/store'
import { groupOrder } from '@/lib/group-order'
import { STRATEGY_DESC, STRATEGY_LABEL, STRATEGY_SHORT, STRATEGYS, type Strategy } from '@/lib/strategy'
import { cn } from '@/lib/utils'

export type LocateTarget = { group?: string; rule?: string; address?: string }

type RuleKind = 'suffix' | 'domain' | 'keyword' | 'cidr' | 'geosite' | 'geoip' | 'compat'

const ADD_KINDS: { value: RuleKind; label: string; ph: string; hint: string }[] = [
  { value: 'suffix', label: '后缀匹配', ph: 'example.org', hint: '匹配 example.org 本身和它的所有子域，如 api.example.org' },
  { value: 'domain', label: '精确匹配', ph: 'www.example.org', hint: '只匹配完整主机名 www.example.org，不包含子域' },
  { value: 'keyword', label: '关键词', ph: 'tracker', hint: '匹配域名中包含该子串的主机名，等同 DOMAIN-KEYWORD' },
  { value: 'cidr', label: 'IP 网段', ph: '1.2.3.0/24', hint: '按 IPv4 网段匹配，等同 IP-CIDR；Yamabiko 不处理 IPv6' },
  { value: 'geosite', label: 'GeoSite', ph: '分类名，如 steam', hint: '保存为 MetaCubeX GeoSite 规则列表，由内核按列表匹配，不展开成逐条域名' },
  { value: 'geoip', label: 'GeoIP', ph: '分类名，如 cn', hint: '保存为 MetaCubeX GeoIP 规则列表，由内核按 IPv4 网段列表匹配' },
  { value: 'compat', label: '兼容规则', ph: 'DOMAIN-SUFFIX,example.org,ai 或 Sing-box JSON', hint: '兼容 Mihomo/Clash 规则行、多行规则与 Sing-box JSON；目标可写组 ID、中文组名或 DIRECT/REJECT' },
]

interface ParsedRule {
  raw: string
  kind: string
  value: string
  target: string
}

function parseRule(raw: string): ParsedRule {
  const p = raw.split(',').map((s) => s.trim())
  if (p.length === 2) return { raw, kind: 'suffix', value: p[0], target: p[1] }
  if (p.length >= 3) return { raw, kind: p[0], value: p.slice(1, -1).join(','), target: p[p.length - 1] }
  return { raw, kind: 'rule', value: raw, target: '' }
}

const KIND_LABEL: Record<string, string> = {
  suffix: '后缀',
  domain: '精确',
  keyword: '关键词',
  cidr: '网段',
  list: '列表',
  geosite: 'GeoSite',
  geoip: 'GeoIP',
}

function groupName(id: string): string {
  if (id === 'direct') return '直连'
  if (id === 'proxy') return '漏网之鱼'
  if (id === 'unknown') return '待内核判定'
  if (id === 'block' || id === 'reject') return '去广告'
  if (id === 'domestic') return '国内直连'
  if (id === 'non-cn') return '非中国'
  if (id === 'smart') return '智能分流'
  return api.groupLabel(id)
}

function isBuiltinRule(target: string, r: ParsedRule): boolean {
  return r.kind === 'suffix' && api.isBuiltinDomain(target, r.value)
}

interface TestResult {
  address: string
  groupId: string
  ruleRaw?: string
  ruleKind?: string
  ruleValue?: string
  builtin?: boolean
  exit?: string
  strategy?: string
  note?: string
}

function resultFromPreview(address: string, p: api.PreviewResult, f: api.Fields | null): TestResult {
  const target = p.target.trim().toLowerCase()
  const groupId = target || 'unknown'
  const result: TestResult = { address: p.address || address, groupId }
  if (p.rule.includes(',')) {
    const rule = parseRule(p.rule)
    result.ruleRaw = p.rule
    result.ruleKind = rule.kind
    result.ruleValue = rule.value
    result.builtin = groupId !== 'direct' && groupId !== 'proxy' && isBuiltinRule(groupId, rule)
  } else {
    result.note = p.rule
  }
  const notes: string[] = []
  if (p.dns) notes.push(`网关 DNS A ${p.dns}`)
  if (p.caveat) notes.push(p.caveat)
  if (notes.length) result.note = notes.join(' · ')
  const exit = p.running ?? p.configured
  if (exit) result.exit = exit
  if (f && Object.prototype.hasOwnProperty.call(f.lanes, groupId)) result.strategy = api.getStrategy(groupId)
  return result
}

async function testAddress(raw: string, f: api.Fields | null): Promise<{ result?: TestResult; error?: string }> {
  const name = raw.trim()
  if (!name) return { error: '请输入域名或 IPv4 地址' }
  try {
    const p = await api.preview(name)
    return { result: resultFromPreview(name, p, f) }
  } catch (e) {
    return { error: e instanceof Error ? e.message : '预览失败' }
  }
}

interface RemoveTarget {
  kind: 'direct' | 'app' | 'rule'
  raw: string
  label: string
  note: string
}

export function Rules({ locate, onLocated }: { locate: LocateTarget | null; onLocated: () => void }) {
  const { fields, status, nodes, busy, runBusy, refresh, gatewayTools, localConfig, pilot } = useStore()
  const [selected, setSelected] = useState('google')
  const [highlight, setHighlight] = useState<string | null>(null)
  const [pickerFor, setPickerFor] = useState<string | null | false>(false)
  const [testAddr, setTestAddr] = useState('')
  const [testRes, setTestRes] = useState<TestResult | null>(null)
  const [testErr, setTestErr] = useState('')
  const [groupOpen, setGroupOpen] = useState(false)
  const [groupInput, setGroupInput] = useState('')
  const [groupErr, setGroupErr] = useState('')
  const [renameOpen, setRenameOpen] = useState(false)
  const [renameTarget, setRenameTarget] = useState<string | null>(null)
  const [renameInput, setRenameInput] = useState('')
  const [renameErr, setRenameErr] = useState('')
  const [china, setChina] = useState(false)
  const [removing, setRemoving] = useState<RemoveTarget | null>(null)
  const [orderOpen, setOrderOpen] = useState(false)
  const highlightRef = useRef<HTMLElement | null>(null)

  useEffect(() => {
    if (fields) setChina(fields.china_direct)
  }, [fields])

  useEffect(() => {
    if (!locate || !fields) return
    let cancelled = false
    if (locate.address) {
      setTestAddr(locate.address)
      void testAddress(locate.address, fields).then(({ result, error }) => {
        if (cancelled) return
        setTestRes(result ?? null)
        setTestErr(error ?? '')
        if (result) {
          if (
            result.groupId === 'direct' ||
            result.groupId === 'proxy' ||
            Object.prototype.hasOwnProperty.call(fields.lanes, result.groupId)
          ) {
            setSelected(result.groupId)
          }
          setHighlight(result.ruleRaw ?? null)
        } else {
          setHighlight(null)
        }
      })
    } else {
      if (locate.group) setSelected(locate.group)
      setHighlight(locate.rule ?? null)
    }
    onLocated()
    return () => {
      cancelled = true
    }
  }, [locate, fields, onLocated])

  useEffect(() => {
    if (!highlight) return
    const t = setTimeout(() => highlightRef.current?.scrollIntoView({ block: 'nearest', behavior: 'smooth' }), 80)
    return () => clearTimeout(t)
  }, [highlight, selected])

  const lanes = useMemo(() => (fields ? Object.keys(fields.lanes) : []), [fields])
  const showChinaRow = lanes.includes('non-cn') && Boolean(localConfig) && !gatewayTools

  const parsed = useMemo(() => {
    const map = new Map<string, ParsedRule[]>()
    for (const raw of fields?.route_rules ?? []) {
      const p = parseRule(raw)
      if (!map.has(p.target)) map.set(p.target, [])
      map.get(p.target)!.push(p)
    }
    return map
  }, [fields])

  // 优先级顺序 = 已保存的分组顺序或 route.rules 推断顺序；自建组、直连、国内直连均可调整，漏网之鱼固定在最后。
  const orderIds = useMemo<string[]>(() => {
    if (!fields) return []
    const ids = groupOrder(fields)
    return showChinaRow ? ids : ids.filter((id) => id !== 'domestic')
  }, [fields, showChinaRow])

  // 只在弹窗里点击「保存并应用」后提交一次顺序，写入配置并重新加载内核。
  const saveOrder = async (next: string[]): Promise<boolean> => {
    try {
      const r = await runBusy(() => api.reorderGroups(next))
      if (!r.ok) {
        notify('调整顺序失败', r.error, 'error')
        return false
      }
      notify('已保存分流组顺序', r.applyError ?? '已按新顺序写入配置并重新加载内核', r.applyError ? 'warning' : 'success', 4200)
      await refresh(['fields', 'status'])
      return true
    } catch (e) {
      notify('调整顺序失败', e instanceof Error ? e.message : undefined, 'error')
      await refresh(['fields'])
      return false
    }
  }

  if (!fields)
    return (
      <div className="animate-page-in mx-auto flex w-full max-w-[1160px] flex-col gap-3">
        <PageHead hint="规则" />
        <p className="px-0.5 text-xs text-muted-foreground">正在读取已保存配置…</p>
      </div>
    )

  const canEditRoute = !pilot || fields.supports_lanes
  const isDirect = selected === 'direct'
  const isProxy = selected === 'proxy'
  const isLane = lanes.includes(selected)
  const st = isLane ? status?.lanes.find((l) => l.name === selected) : undefined
  const customLane = isLane && !api.GROUPS.some((g) => g.id === selected)

  const countOf = (id: string): number => {
    if (id === 'direct') return (parsed.get('direct')?.length ?? 0) + fields.direct.length + fields.apps_direct.length
    if (id === 'proxy') return parsed.get('proxy')?.length ?? 0
    return parsed.get(id)?.length ?? 0
  }

  const laneSub = (id: string) => {
    const exit = status?.lanes.find((l) => l.name === id)?.exit ?? fields.lanes[id] ?? fields.active
    return `${exit} · ${STRATEGY_LABEL[api.getStrategy(id)] ?? '手动选择'}`
  }

  const laneTone = (id: string): 'ok' | 'warn' | 'err' | 'idle' => {
    const l = status?.lanes.find((x) => x.name === id)
    if (!l) return 'idle'
    if (l.starting) return 'warn'
    if (l.closed) return 'err'
    return 'ok'
  }

  const groupRules = parsed.get(selected) ?? []
  const builtinRules = isLane ? groupRules.filter((r) => isBuiltinRule(selected, r)) : []
  const customRules = isLane ? groupRules.filter((r) => !isBuiltinRule(selected, r)) : groupRules

  const strategy = isLane ? (api.getStrategy(selected) as Strategy) : 'manual'
  const laneExit = isLane ? (st?.exit ?? fields.lanes[selected] ?? fields.active) : ''
  const exitNode = isLane ? nodes.find((n) => n.name === laneExit) : undefined

  const saveChina = async (v: boolean) => {
    setChina(v)
    try {
      const r = await runBusy(() => api.saveField('toggle', 'china_direct', v))
      if (!r.ok) {
        setChina(!v)
        return notify('操作失败', r.error, 'error')
      }
      notify('已保存国内直连', r.applyError, r.applyError ? 'warning' : 'success')
      await refresh(['fields'])
    } catch (e) {
      setChina(!v)
      notify('操作失败', e instanceof Error ? e.message : undefined, 'error')
    }
  }

  const setStrategy = async (lane: string, next: Strategy) => {
    if (next === api.getStrategy(lane)) return
    try {
      const r = await runBusy(() => api.setStrategy(lane, next))
      if (!r.ok) return notify('操作失败', r.error, 'error')
      notify(`${api.groupLabel(lane)} 策略已改为「${STRATEGY_LABEL[next]}」`, STRATEGY_DESC[next], 'success', 3600)
      await refresh(['fields', 'status'])
    } catch (e) {
      notify('操作失败', e instanceof Error ? e.message : undefined, 'error')
    }
  }

  const createGroup = async () => {
    const name = groupInput.trim()
    if (!name) return setGroupErr('请输入组名')
    setGroupErr('')
    try {
      const r = await runBusy(() => api.createGroup(name))
      if (!r.ok) return setGroupErr(r.error ?? '创建失败')
      const id = r.id ?? name.toLowerCase()
      notify(`已新建分流组 ${name}`, r.applyError ?? '沿用当前默认节点', r.applyError ? 'warning' : 'success', 4200)
      setGroupOpen(false)
      setGroupInput('')
      setSelected(id)
      setHighlight(null)
      await refresh(['fields', 'status'])
    } catch (e) {
      setGroupErr(e instanceof Error ? e.message : '创建失败')
    }
  }

  const openRename = (id: string) => {
    setRenameTarget(id)
    setRenameInput(groupName(id))
    setRenameErr('')
    setRenameOpen(true)
  }

  const renameGroup = async () => {
    const id = renameTarget
    if (!id) return
    const name = renameInput.trim()
    if (!name) return setRenameErr('请输入组名')
    const previous = groupName(id)
    setRenameErr('')
    try {
      const r = await runBusy(() => api.renameGroup(id, name))
      if (!r.ok) return setRenameErr(r.error ?? '重命名失败')
      notify('已重命名分流组', previous === name ? name : `${previous} → ${name}`, 'success', 3600)
      setRenameOpen(false)
      setRenameTarget(null)
      await refresh(['fields', 'status'])
    } catch (e) {
      setRenameErr(e instanceof Error ? e.message : '重命名失败')
    }
  }

  const installDefaults = async () => {
    try {
      const result = await runBusy(api.installDefaultRules)
      if (!result.ok) return notify('默认规则添加失败', result.error, 'error')
      await refresh(['fields'])
      setSelected('ai')
      notify('已合并默认规则', result.applyError ?? result.report, result.applyError ? 'warning' : 'success')
    } catch (error) {
      notify('默认规则添加失败', error instanceof Error ? error.message : undefined, 'error')
    }
  }

  const refreshSources = async () => {
    try {
      const result = await runBusy(api.refreshDefaultRules)
      if (!result.ok) return notify('规则源刷新失败', result.error, 'error')
      await refresh(['fields'])
      notify('规则源已刷新', result.applyError ?? result.report ?? '下载完成并重新加载内核', result.applyError ? 'warning' : 'success', 4200)
    } catch (error) {
      notify('规则源刷新失败', error instanceof Error ? error.message : undefined, 'error')
    }
  }

  const runTest = async () => {
    const { result, error } = await testAddress(testAddr, fields)
    if (error) {
      setTestErr(error)
      setTestRes(null)
      return
    }
    setTestErr('')
    setTestRes(result ?? null)
  }

  const locateFromTest = () => {
    if (!testRes) return
    if (
      testRes.groupId === 'direct' ||
      testRes.groupId === 'proxy' ||
      Object.prototype.hasOwnProperty.call(fields.lanes, testRes.groupId)
    ) {
      setSelected(testRes.groupId)
    }
    setHighlight(testRes.ruleRaw ?? null)
  }

  const removeEntry = async (): Promise<boolean> => {
    if (!removing) return false
    const { kind, raw, label } = removing
    try {
      const r = await runBusy(() => api.removeEntry(kind, raw))
      if (!r.ok) {
        notify('删除失败', r.error, 'error')
        return false
      }
      notify(`已删除 ${label}`, r.applyError, r.applyError ? 'warning' : 'success')
      if (highlight === raw) setHighlight(null)
      await refresh(['fields'])
      return true
    } catch (error) {
      notify('操作失败', error instanceof Error ? error.message : undefined, 'error')
      return false
    }
  }

  const openRemove = (kind: 'direct' | 'app' | 'rule', raw: string, label: string, note: string) => setRemoving({ kind, raw, label, note })

  return (
    <div className="animate-page-in mx-auto flex w-full max-w-[1160px] flex-col gap-3">
      <PageHead
        hint="点左侧分流组，管理它的域名规则、出口与选点策略"
        actions={
          <>
            <form
              className="flex items-center gap-1.5"
              onSubmit={(e) => {
                e.preventDefault()
                void runTest()
              }}
            >
              <div className="relative w-[190px] sm:w-[220px]">
                <Search className="pointer-events-none absolute left-2.5 top-1/2 size-3.5 -translate-y-1/2 text-muted-foreground" />
                <Input
                  value={testAddr}
                  onChange={(e) => setTestAddr(e.target.value)}
                  placeholder="测试域名或 IP，如 api.openai.com"
                  className="h-8 pl-8 pr-8 text-xs"
                />
                {testAddr && (
                  <button
                    type="button"
                    aria-label="清除"
                    onClick={() => setTestAddr('')}
                    className="absolute right-1 top-1/2 grid size-6 -translate-y-1/2 place-items-center rounded-md text-muted-foreground hover:bg-secondary hover:text-foreground"
                  >
                    <X className="size-3.5" />
                  </button>
                )}
              </div>
              <Button type="submit" variant="outline" size="sm">测试</Button>
            </form>
            {localConfig && !gatewayTools && (
              <Button variant="outline" size="sm" disabled={busy || !fields.supports_lanes} onClick={() => void installDefaults()}>
                添加默认规则源
              </Button>
            )}
            {localConfig && !gatewayTools && fields.route_rules.some((rule) => rule.startsWith('list,https://raw.githubusercontent.com/MetaCubeX/meta-rules-dat/')) && (
              <Button variant="outline" size="sm" disabled={busy || !status} onClick={() => void refreshSources()}>
                刷新规则源
              </Button>
            )}
            <Button
              variant="default"
              size="sm"
              disabled={!fields.supports_lanes}
              title={fields.supports_lanes ? undefined : '分流组需要 TUN 模式和 nodes 配置'}
              onClick={() => {
                setGroupInput('')
                setGroupErr('')
                setGroupOpen(true)
              }}
            >
              <Plus className="size-3.5" /> 新建分流组
            </Button>
          </>
        }
      />

      {(testRes || testErr) && (
        <ListCard className="border-primary/30">
          {testErr ? (
            <div className="flex items-center gap-2 px-3.5 py-2.5 text-xs text-amber">
              <span className="flex-1">{testErr}</span>
              <button type="button" onClick={() => setTestErr('')} aria-label="关闭测试结果" className="grid size-6 place-items-center rounded-md text-muted-foreground hover:bg-secondary hover:text-foreground">
                <X className="size-3.5" />
              </button>
            </div>
          ) : testRes ? (
            <div className="flex flex-wrap items-center gap-x-2.5 gap-y-1.5 px-3.5 py-2.5 text-[12.5px]">
              <Dot tone={testRes.groupId === 'direct' ? 'ok' : 'acc'} />
              <span className="font-mono text-fg">{testRes.address}</span>
              <ChevronRight className="size-3.5 shrink-0 text-faint" />
              <span className="text-muted-foreground">{testRes.ruleRaw || testRes.note?.startsWith('命中') ? '命中' : '去向'}</span>
              <span className="font-medium text-foreground">{groupName(testRes.groupId)}</span>
              {testRes.ruleKind && (
                <>
                  <Badge plain variant={testRes.ruleKind.startsWith('geo') || testRes.ruleKind === 'list' ? 'accent' : 'muted'}>{KIND_LABEL[testRes.ruleKind] ?? testRes.ruleKind}</Badge>
                  <span className="font-mono text-[12px] text-fg-2">{testRes.ruleValue}</span>
                  <span className={cn('text-[11px]', testRes.builtin ? 'text-faint' : 'text-primary')}>{testRes.builtin ? '内置' : '自定义'}</span>
                </>
              )}
              {testRes.note && <span className="text-[11.5px] text-muted-foreground">{testRes.note}</span>}
              <span className="ml-auto flex items-center gap-2">
                {testRes.exit && (
                  <span className="text-[11.5px] text-muted-foreground">出口 <span className="text-fg-2">{testRes.exit}</span></span>
                )}
                {testRes.strategy && <Badge plain>{STRATEGY_LABEL[testRes.strategy] ?? testRes.strategy}</Badge>}
                <button type="button" onClick={locateFromTest} className="text-[11.5px] font-medium text-primary hover:underline">查看规则</button>
                <button type="button" onClick={() => setTestRes(null)} aria-label="关闭测试结果" className="grid size-6 place-items-center rounded-md text-muted-foreground hover:bg-secondary hover:text-foreground">
                  <X className="size-3.5" />
                </button>
              </span>
            </div>
          ) : null}
        </ListCard>
      )}

      <ListCard>
        <div className="flex flex-wrap items-center gap-x-5 gap-y-2 px-3.5 py-2">
          <div className="flex flex-wrap items-center gap-2">
            <span className="text-[12.5px] text-fg-2">国内直连</span>
            <span className="hidden items-center gap-2 text-[11.5px] text-muted-foreground lg:inline-flex">中国大陆 IPv4 网段直连；关闭不会删除手动直连条目</span>
            <Switch aria-label="国内直连" checked={china} disabled={busy} onCheckedChange={(v) => void saveChina(v)} />
          </div>
          <div className="flex flex-wrap items-center gap-2">
            <span className="text-[12.5px] text-fg-2">IPv6 路由</span>
            <Badge plain variant={fields.route_ipv6 === 'block' ? 'muted' : 'green'}>
              {fields.route_ipv6 === 'direct' ? '直连' : fields.route_ipv6 === 'tunnel' ? '走隧道' : '阻断'}
            </Badge>
            <span className="text-[11.5px] text-faint">只读 · 由配置决定</span>
          </div>
          <div className="ml-auto flex items-center gap-3 font-mono text-[11px] text-muted-foreground">
            <span>共 {fields.route_rules.length} 条路由规则</span>
            <span className="hidden sm:inline">{lanes.length} 个分流组</span>
          </div>
        </div>
      </ListCard>

      <div className="grid grid-cols-1 items-start gap-3 lg:grid-cols-[292px_minmax(0,1fr)]">
        {/* 左：分流组列表（顺序 = 规则匹配优先级） */}
        <ListCard className="min-w-0 lg:sticky lg:top-1">
          <ListHead>
            分流组
            <span className="text-[11.5px] font-normal text-muted-foreground">{lanes.length} 个出口</span>
            <Button variant="outline" size="sm" className="ml-auto" disabled={busy || !canEditRoute} onClick={() => setOrderOpen(true)}>
              <ArrowUpDown className="size-3" /> 调整顺序
            </Button>
          </ListHead>
          <div className="p-1.5">
            {orderIds.map((id) => {
              const isDomestic = id === 'domestic'
              return (
                <GroupRow
                  key={id}
                  id={id}
                  label={isDomestic ? '国内直连' : groupName(id)}
                  sub={
                    isDomestic
                      ? china
                        ? '中国大陆 IPv4 · 已启用'
                        : '中国大陆 IPv4 · 已关闭'
                      : id === 'direct'
                        ? '本机网络'
                        : id === 'block' || id === 'reject'
                          ? '拦截匹配域名'
                          : laneSub(id)
                  }
                  count={isDomestic ? 0 : countOf(id)}
                  tone={isDomestic || id === 'direct' || id === 'block' || id === 'reject' ? 'idle' : laneTone(id)}
                  active={selected === id}
                  onClick={() => {
                    setSelected(id)
                    setHighlight(null)
                  }}
                />
              )
            })}
            <div className="mx-1 my-1.5 h-px bg-line-2" />
            <GroupRow
              id="proxy"
              label="漏网之鱼"
              sub={`兜底 · ${status?.active ?? fields.active}`}
              count={countOf('proxy')}
              tone="idle"
              active={isProxy}
              onClick={() => {
                setSelected('proxy')
                setHighlight(null)
              }}
            />
          </div>
          <ListFoot>
            同类域名规则按<span className="font-medium text-fg-2">最具体者胜</span>匹配。点击「调整顺序」在弹窗中重排分流组优先级，保存后统一重写配置规则顺序并重新加载内核；「国内直连」仅保存列表位置，「漏网之鱼」固定在最后。
          </ListFoot>
        </ListCard>

        {/* 右：分组详情 */}
        <ListCard className="min-w-0">
          <div className="flex flex-wrap items-center gap-x-2 gap-y-1.5 border-b border-line-2 px-3.5 py-3">
            <h2 className="text-[15px] font-semibold leading-5 tracking-[-.01em]">
              {groupName(selected)}
            </h2>
            <span className="font-mono text-[11px] text-faint">{selected}</span>
            {isLane && st?.starting ? (
              <Badge plain variant="amber"><Dot tone="warn" className="animate-pulse-dot" /> 握手中</Badge>
            ) : isLane && st?.closed ? (
              <Badge plain variant="red"><Dot tone="err" /> 不可用</Badge>
            ) : isLane && st ? (
              <Badge plain variant="green"><Dot tone="ok" /> 在线</Badge>
            ) : null}
            {customLane && (
              <>
                <Badge plain variant="accent">自建</Badge>
                <button
                  type="button"
                  onClick={() => openRename(selected)}
                  title="重命名分流组"
                  aria-label={`重命名分流组 ${groupName(selected)}`}
                  className="inline-flex h-6 items-center gap-1 rounded-md px-1.5 text-[11px] text-muted-foreground transition-colors hover:bg-secondary hover:text-fg-2 focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring/50"
                >
                  <Pencil className="size-3" />
                  重命名
                </button>
              </>
            )}
            <span className="ml-auto hidden text-[11.5px] text-muted-foreground sm:inline">
              {isLane ? '出口、策略和规则修改自动应用' : '规则修改自动应用'}
            </span>
          </div>

          {isLane && (
            <div className="border-b border-line-2 px-3.5 py-3">
              <div className="flex flex-col gap-2.5 sm:flex-row sm:flex-wrap sm:items-start sm:gap-x-6">
                <div className="min-w-0 shrink-0">
                  <div className="mb-1 text-[11px] font-semibold uppercase tracking-[.045em] text-muted-foreground">出口节点</div>
                  <PillSelect
                    name={laneExit}
                    tone={st?.starting ? 'warn' : st?.closed ? 'err' : 'ok'}
                    onClick={() => setPickerFor(selected)}
                    title="选择出口节点"
                    className="max-w-[280px]"
                  />
                  {st?.starting ? (
                    <span className="ml-2 inline-flex items-center gap-1 text-[11.5px] text-amber"><Dot tone="warn" className="animate-pulse-dot" /> 握手中</span>
                  ) : pilot ? (
                    exitNode ? (
                      <span className="ml-2 inline-flex align-middle"><NodeLatencyPair node={exitNode} /></span>
                    ) : st?.rtt_ms != null ? (
                      <span className="ml-2 inline-flex align-middle"><Rtt ms={st.rtt_ms} /></span>
                    ) : null
                  ) : st?.rtt_ms != null ? (
                    <span className="ml-2 inline-flex align-middle"><Rtt ms={st.rtt_ms} /></span>
                  ) : null}
                </div>
                {gatewayTools && (
                  <div className="min-w-0 flex-1">
                    <div className="mb-1 text-[11px] font-semibold uppercase tracking-[.045em] text-muted-foreground">选点策略</div>
                    <div className="flex flex-wrap items-center gap-x-2.5 gap-y-1.5">
                      <Segmented
                        ariaLabel={`${api.groupLabel(selected)} 选点策略`}
                        size="sm"
                        value={strategy}
                        options={STRATEGYS.map((s) => ({ value: s, label: STRATEGY_LABEL[s] }))}
                        onChange={(v) => void setStrategy(selected, v)}
                      />
                      <span className="text-[11.5px] text-muted-foreground">{STRATEGY_SHORT[strategy]}</span>
                    </div>
                  </div>
                )}
              </div>
              {gatewayTools && <p className="mt-2 text-[11.5px] leading-relaxed text-muted-foreground">{STRATEGY_DESC[strategy]}</p>}
            </div>
          )}

          {isProxy && (
            <div className="border-b border-line-2 px-3.5 py-3">
              <div className="mb-1 text-[11px] font-semibold uppercase tracking-[.045em] text-muted-foreground">默认出口</div>
              <PillSelect
                name={status?.active ?? fields.active}
                tone={status ? 'ok' : 'idle'}
                onClick={() => setPickerFor(null)}
                title="切换默认出口节点"
                className="max-w-[320px]"
              />
              <p className="mt-2 text-[11.5px] leading-relaxed text-muted-foreground">
                未命中任何分流组规则的连接走默认出口（已保存 <span className="font-mono text-fg-2">{fields.active}</span>）；也可以在这里给默认出口单独加域名规则。
              </p>
            </div>
          )}

          {isDirect && (
            <div className="border-b border-line-2 px-3.5 py-3">
              <div className="mb-1 text-[11px] font-semibold uppercase tracking-[.045em] text-muted-foreground">出口</div>
              <div className="text-[12.5px] font-medium">直连 · 不走节点，经本机网络发出</div>
              <p className="mt-1.5 text-[11.5px] leading-relaxed text-muted-foreground">在下方添加域名规则可把指定站点直接设为直连；还能维护直连网段与直连应用。</p>
            </div>
          )}

          {/* 自定义规则 */}
          <div className="border-b border-line-2 px-3.5 py-2.5">
            <div className="flex items-center justify-between gap-2">
              <span className="text-[11px] font-semibold uppercase tracking-[.045em] text-muted-foreground">
                {isDirect ? '直连规则' : '自定义规则'}
                <span className="ml-1.5 font-mono font-normal normal-case tracking-normal text-faint">{customRules.length}</span>
              </span>
              {customRules.length === 0 && (
                <span className="text-[11px] text-faint">{selected === 'domestic' ? '由内核维护中国大陆 IPv4 网段' : '暂无，在下方添加'}</span>
              )}
            </div>
          </div>
          {customRules.map((r) => (
            <RuleRow
              key={r.raw}
              rule={r}
              highlighted={highlight === r.raw}
              rowRef={highlight === r.raw ? highlightRef : undefined}
              onRemove={() => openRemove('rule', r.raw, r.value, `${KIND_LABEL[r.kind] ?? r.kind} 规则`)}
            />
          ))}

          {canEditRoute && selected !== 'domestic' && <AddRuleForm key={selected} target={selected} onAdded={setHighlight} />}

          {builtinRules.length > 0 && (
            <>
              <div className="border-b border-line-2 px-3.5 py-2.5">
                <div className="flex items-center justify-between gap-2">
                  <span className="text-[11px] font-semibold uppercase tracking-[.045em] text-muted-foreground">
                    内置域名
                    <span className="ml-1.5 font-mono font-normal normal-case tracking-normal text-faint">{builtinRules.length}</span>
                  </span>
                  <span className="hidden text-[11px] text-faint sm:inline">随分流组自带 · 悬停 × 可删除单个域名</span>
                </div>
              </div>
              <div className="flex flex-wrap gap-1.5 border-b border-line-2 px-3.5 py-2.5">
                {builtinRules.map((r) => (
                  <BuiltinChip
                    key={r.raw}
                    rule={r}
                    highlighted={highlight === r.raw}
                    chipRef={highlight === r.raw ? highlightRef : undefined}
                    onRemove={() => openRemove('rule', r.raw, r.value, '删除此域名规则后，将按其余规则匹配')}
                  />
                ))}
              </div>
            </>
          )}

          {isDirect && canEditRoute && (
            <>
              <SimpleAddList
                title="直连网段"
                rows={fields.direct}
                placeholder="192.168.10.0/24"
                hint="对齐的 IPv4 网段或单个 IP，如 192.168.10.0/24"
                addLabel="添加网段"
                onAdd={api.addDirect}
                onRemove={(row) => openRemove('direct', row, row, '直连网段')}
                highlight={highlight}
              />
              {!pilot && <SimpleAddList
                title="直连应用"
                rows={fields.apps_direct}
                placeholder="如 ssh"
                hint="内核网络空间中可识别的本地进程名"
                addLabel="添加应用"
                onAdd={api.addApp}
                onRemove={(row) => openRemove('app', row, row, '直连应用')}
                highlight={highlight}
              />}
            </>
          )}

          <ListFoot>
            后缀匹配包含子域（example.org 也匹配 api.example.org），精确匹配只认完整主机名；GeoSite / GeoIP 会保存为内核缓存的规则列表，不展开成逐条域名。规则保存后自动应用。
          </ListFoot>
        </ListCard>
      </div>

      {/* 新建分流组 */}
      <Dialog open={groupOpen} onOpenChange={(v) => { if (!busy) setGroupOpen(v) }}>
        <DialogContent>
          <DialogHeader>
            <DialogTitle>新建分流组</DialogTitle>
            <DialogDescription>支持中文、英文、数字、-、_ 和空格，限 1–32 个字符，不能与已有分流组重名。新组沿用当前默认节点，创建后可在组内直接添加域名规则。</DialogDescription>
          </DialogHeader>
          <DialogBody>
            <form
              onSubmit={(e) => {
                e.preventDefault()
                void createGroup()
              }}
            >
              <Input
                value={groupInput}
                onChange={(e) => setGroupInput(e.target.value)}
                placeholder="如 工作 / work"
                className="text-xs"
                autoComplete="off"
                autoFocus
              />
              {groupErr && <p className="mt-1.5 text-[11.5px] text-destructive">{groupErr}</p>}
            </form>
          </DialogBody>
          <DialogFooter>
            <Button variant="secondary" disabled={busy} onClick={() => setGroupOpen(false)}>取消</Button>
            <Button variant="default" disabled={busy} onClick={() => void createGroup()}>创建</Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>

      {/* 重命名自建分流组 */}
      <Dialog open={renameOpen} onOpenChange={(v) => { if (!busy) { setRenameOpen(v); if (!v) setRenameTarget(null) } }}>
        <DialogContent>
          <DialogHeader>
            <DialogTitle>重命名分流组</DialogTitle>
            <DialogDescription>支持中文、英文、数字、-、_ 和空格，限 1–32 个字符。重命名只修改显示名称，组内规则、出口与策略保持不变。</DialogDescription>
          </DialogHeader>
          <DialogBody>
            <form
              onSubmit={(e) => {
                e.preventDefault()
                void renameGroup()
              }}
            >
              <Input
                value={renameInput}
                onChange={(e) => setRenameInput(e.target.value)}
                placeholder="如 工作"
                className="text-xs"
                autoComplete="off"
                autoFocus
              />
              {renameErr && <p className="mt-1.5 text-[11.5px] text-destructive">{renameErr}</p>}
            </form>
          </DialogBody>
          <DialogFooter>
            <Button
              variant="secondary"
              disabled={busy}
              onClick={() => {
                setRenameOpen(false)
                setRenameTarget(null)
              }}
            >
              取消
            </Button>
            <Button variant="default" disabled={busy} onClick={() => void renameGroup()}>保存</Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>

      {/* 删除确认 */}
      <ConfirmDialog
        open={removing != null}
        onOpenChange={(v) => !v && setRemoving(null)}
        title="删除规则"
        description={
          removing ? (
            <>将删除 <span className="font-mono text-fg-2">{removing.label}</span>（{removing.note}）。删除后立即生效。</>
          ) : undefined
        }
        confirmLabel="删除"
        danger
        onConfirm={removeEntry}
      />

      <NodePicker
        open={pickerFor !== false}
        onOpenChange={(v) => !v && setPickerFor(false)}
        lane={pickerFor === false ? null : pickerFor}
        laneName={pickerFor ? api.groupLabel(pickerFor) : '漏网之鱼'}
        onSwitched={() => void refresh(['status', 'fields'])}
      />

      {orderOpen && (
        <GroupOrderDialog
          order={orderIds}
          busy={busy}
          labelOf={(id) => (id === 'domestic' ? '国内直连' : groupName(id))}
          subOf={(id) =>
            id === 'direct'
              ? '直连 · 不走节点，经本机网络发出'
              : id === 'block' || id === 'reject'
                ? '拦截匹配域名'
                : id === 'domestic'
                  ? china
                    ? '中国大陆 IPv4 网段 · 已启用'
                    : '中国大陆 IPv4 网段 · 已关闭'
                  : id === 'proxy'
                    ? `兜底 · ${status?.active ?? fields.active}`
                    : laneSub(id)
          }
          onClose={() => setOrderOpen(false)}
          onSave={saveOrder}
        />
      )}
    </div>
  )
}

function GroupOrderDialog({
  order,
  busy,
  labelOf,
  subOf,
  onClose,
  onSave,
}: {
  order: string[]
  busy: boolean
  labelOf: (id: string) => string
  subOf: (id: string) => string
  onClose: () => void
  onSave: (order: string[]) => Promise<boolean>
}) {
  const [draft, setDraft] = useState(order)
  const [saving, setSaving] = useState(false)
  const [drag, setDrag] = useState<{ id: string; over: number } | null>(null)
  const dragState = useRef<{ id: string; over: number; pointerId: number } | null>(null)
  const rowRefs = useRef(new Map<string, HTMLDivElement>())
  const disabled = saving || busy
  const changed = draft.length !== order.length || draft.some((id, i) => id !== order[i])

  const move = (id: string, delta: number) => {
    if (disabled) return
    const from = draft.indexOf(id)
    const to = from + delta
    if (from < 0 || to < 0 || to >= draft.length) return
    const next = draft.slice()
    next.splice(from, 1)
    next.splice(to, 0, id)
    setDraft(next)
  }

  const onGripDown = (id: string) => (e: ReactPointerEvent<HTMLButtonElement>) => {
    if (disabled || dragState.current || e.button !== 0) return
    e.preventDefault()
    e.stopPropagation()
    e.currentTarget.setPointerCapture(e.pointerId)
    const over = draft.indexOf(id)
    dragState.current = { id, over, pointerId: e.pointerId }
    setDrag({ id, over })
  }

  const onGripMove = (e: ReactPointerEvent<HTMLButtonElement>) => {
    const d = dragState.current
    if (!d || e.pointerId !== d.pointerId) return
    let over = draft.length
    for (let i = 0; i < draft.length; i++) {
      const el = rowRefs.current.get(draft[i])
      if (!el) continue
      const r = el.getBoundingClientRect()
      if (e.clientY < r.top + r.height / 2) {
        over = i
        break
      }
    }
    d.over = over
    setDrag((prev) => (prev && prev.id === d.id && prev.over === over ? prev : { id: d.id, over }))
  }

  const finishDrag = (e: ReactPointerEvent<HTMLButtonElement>, commit: boolean) => {
    const d = dragState.current
    if (!d || e.pointerId !== d.pointerId) return
    dragState.current = null
    try {
      e.currentTarget.releasePointerCapture(e.pointerId)
    } catch {
      /* 指针已释放 */
    }
    setDrag(null)
    if (!commit) return
    const from = draft.indexOf(d.id)
    if (from < 0) return
    let to = d.over
    if (to > from) to -= 1
    to = Math.max(0, Math.min(draft.length - 1, to))
    if (to === from) return
    const next = draft.slice()
    next.splice(from, 1)
    next.splice(to, 0, d.id)
    setDraft(next)
  }

  const onGripKey = (id: string) => (e: ReactKeyboardEvent<HTMLButtonElement>) => {
    if (e.key !== 'ArrowUp' && e.key !== 'ArrowDown') return
    e.preventDefault()
    move(id, e.key === 'ArrowUp' ? -1 : 1)
  }

  // 插入指示线：落在第 i 行上沿（over === i），或最后一行下沿（over === len）；无变化的落点不显示。
  const dropEdge = (i: number): 'before' | 'after' | null => {
    if (!drag) return null
    const from = draft.indexOf(drag.id)
    if (drag.over === from || drag.over === from + 1) return null
    if (drag.over === i) return 'before'
    if (drag.over === draft.length && i === draft.length - 1) return 'after'
    return null
  }

  const save = async () => {
    if (disabled || !changed) return
    setSaving(true)
    try {
      if (await onSave(draft)) onClose()
    } finally {
      setSaving(false)
    }
  }

  return (
    <Dialog open onOpenChange={(v) => { if (!v && !disabled) onClose() }}>
      <DialogContent className="w-[min(520px,calc(100vw-32px))]">
        <DialogHeader>
          <DialogTitle>调整分流组顺序</DialogTitle>
          <DialogDescription>
            从上到下就是规则匹配优先级，越靠上的分组越先命中。拖动左侧手柄或点击 ↑ ↓ 调整；点击「保存并应用」后才会写入配置并重新加载内核。
          </DialogDescription>
        </DialogHeader>
        <DialogBody className="pb-2">
          <div className="flex flex-col">
            {draft.map((id, i) => {
              const label = labelOf(id)
              const edge = dropEdge(i)
              return (
                <div
                  key={id}
                  ref={(el) => {
                    if (el) rowRefs.current.set(id, el)
                    else rowRefs.current.delete(id)
                  }}
                  className={cn(
                    'relative flex min-h-[44px] items-center gap-1.5 rounded-lg py-1.5 pl-1 pr-1.5 transition-colors',
                    drag?.id === id ? 'bg-primary-soft opacity-45' : 'hover:bg-secondary',
                  )}
                >
                  {edge && (
                    <span aria-hidden="true" className={cn('pointer-events-none absolute left-1 right-1 z-10 h-[2px] rounded-full bg-primary', edge === 'before' ? '-top-px' : '-bottom-px')}>
                      <span className="absolute -left-px top-1/2 size-1.5 -translate-y-1/2 rounded-full bg-primary" />
                    </span>
                  )}
                  <button
                    type="button"
                    disabled={disabled}
                    aria-label={`拖动调整「${label}」的顺序，或按上下方向键移动`}
                    title="拖动调整顺序（也可聚焦后按 ↑ ↓）"
                    onClick={(e) => e.stopPropagation()}
                    onPointerDown={onGripDown(id)}
                    onPointerMove={onGripMove}
                    onPointerUp={(e) => finishDrag(e, true)}
                    onPointerCancel={(e) => finishDrag(e, false)}
                    onKeyDown={onGripKey(id)}
                    className="flex h-8 w-5 shrink-0 cursor-grab touch-none items-center justify-center rounded-md text-faint outline-none transition-[background-color,color] hover:bg-secondary hover:text-muted-foreground focus-visible:ring-2 focus-visible:ring-ring/50 active:cursor-grabbing disabled:cursor-default disabled:opacity-40"
                  >
                    <GripVertical className="size-3.5" />
                  </button>
                  <span className="w-4 shrink-0 text-center font-mono text-[10.5px] text-faint">{i + 1}</span>
                  <Dot tone="idle" />
                  <span className="flex min-w-0 flex-1 flex-col">
                    <span className="flex items-baseline gap-1.5">
                      <span className="truncate text-[12.5px] font-medium text-fg-2">{label}</span>
                      <span className="truncate font-mono text-[10.5px] text-faint">{id}</span>
                    </span>
                    <span className="mt-0.5 block truncate text-[11px] text-muted-foreground">{subOf(id)}</span>
                  </span>
                  <button
                    type="button"
                    disabled={disabled || i === 0}
                    aria-label={`上移 ${label}`}
                    title="上移"
                    onClick={() => move(id, -1)}
                    className="grid size-6 shrink-0 place-items-center rounded-md text-muted-foreground outline-none transition-colors hover:bg-secondary hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring/50 disabled:pointer-events-none disabled:opacity-25"
                  >
                    <ChevronUp className="size-3.5" />
                  </button>
                  <button
                    type="button"
                    disabled={disabled || i === draft.length - 1}
                    aria-label={`下移 ${label}`}
                    title="下移"
                    onClick={() => move(id, 1)}
                    className="grid size-6 shrink-0 place-items-center rounded-md text-muted-foreground outline-none transition-colors hover:bg-secondary hover:text-foreground focus-visible:ring-2 focus-visible:ring-ring/50 disabled:pointer-events-none disabled:opacity-25"
                  >
                    <ChevronDown className="size-3.5" />
                  </button>
                </div>
              )
            })}
            <div className="mx-1 my-1.5 h-px bg-line-2" />
            <div className="flex min-h-[44px] items-center gap-1.5 rounded-lg py-1.5 pl-8 pr-1.5">
              <Dot tone="idle" />
              <span className="flex min-w-0 flex-1 flex-col">
                <span className="flex items-baseline gap-1.5">
                  <span className="truncate text-[12.5px] font-medium text-fg-2">漏网之鱼</span>
                  <span className="truncate font-mono text-[10.5px] text-faint">proxy</span>
                </span>
                <span className="mt-0.5 block truncate text-[11px] text-muted-foreground">{subOf('proxy')}</span>
              </span>
              <Badge plain className="ml-auto">固定在最后</Badge>
            </div>
          </div>
        </DialogBody>
        <DialogFooter>
          <span className="mr-auto hidden text-[11px] leading-snug text-muted-foreground sm:inline">保存后写入配置并重载内核</span>
          <Button variant="secondary" disabled={disabled} onClick={onClose}>取消</Button>
          <Button variant="default" disabled={disabled || !changed} onClick={() => void save()}>
            {saving ? '正在应用…' : '保存并应用'}
          </Button>
        </DialogFooter>
      </DialogContent>
    </Dialog>
  )
}

function GroupRow({
  id,
  label,
  sub,
  count,
  tone,
  active,
  onClick,
}: {
  id: string
  label: string
  sub: string
  count: number
  tone: 'ok' | 'warn' | 'err' | 'idle' | 'acc'
  active: boolean
  onClick: () => void
}) {
  return (
    <div
      role="button"
      tabIndex={0}
      aria-current={active ? 'true' : undefined}
      onClick={onClick}
      onKeyDown={(e) => {
        if (e.target !== e.currentTarget) return
        if (e.key === 'Enter' || e.key === ' ') {
          e.preventDefault()
          onClick()
        }
      }}
      className={cn(
        'relative flex min-h-[46px] w-full cursor-pointer items-center gap-1.5 rounded-lg py-1.5 pl-2.5 pr-2 outline-none transition-colors focus-visible:ring-2 focus-visible:ring-ring/50',
        active ? 'bg-primary-soft' : 'hover:bg-secondary',
      )}
    >
      <Dot tone={tone} />
      <span className="flex min-w-0 flex-1 flex-col">
        <span className="flex items-baseline gap-1.5">
          <span className={cn('truncate text-[12.5px] font-medium', active ? 'text-primary' : 'text-fg-2')}>{label}</span>
          <span className="truncate font-mono text-[10.5px] text-faint">{id}</span>
        </span>
        <span className="mt-0.5 block truncate text-[11px] text-muted-foreground">{sub}</span>
      </span>
      {count > 0 && <span className="shrink-0 px-1 font-mono text-[11px] text-muted-foreground">{count}</span>}
    </div>
  )
}

function RuleRow({
  rule,
  highlighted,
  rowRef,
  onRemove,
}: {
  rule: ParsedRule
  highlighted: boolean
  rowRef?: RefObject<HTMLElement | null>
  onRemove: () => void
}) {
  return (
    <div
      ref={rowRef as RefObject<HTMLDivElement>}
      className={cn(
        'group/row flex h-9 items-center gap-2 border-b border-line-2 px-3.5 transition-colors last:border-b-0 hover:bg-card-2',
        highlighted && 'bg-primary-soft shadow-[inset_2px_0_0_var(--accent)]',
      )}
    >
      <Badge plain variant={rule.kind.startsWith('geo') ? 'accent' : 'muted'} className="w-[52px] justify-center">
        {KIND_LABEL[rule.kind] ?? rule.kind}
      </Badge>
      <span className="min-w-0 flex-1 truncate font-mono text-[12px] text-fg-2">{rule.value}</span>
      <button
        type="button"
        onClick={onRemove}
        aria-label={`删除 ${rule.value}`}
        title="删除规则"
        className="grid size-6 shrink-0 place-items-center rounded-md text-faint opacity-0 transition-[opacity,background-color,color] hover:bg-destructive-soft hover:text-destructive group-hover/row:opacity-100 focus-visible:opacity-100"
      >
        <Trash2 className="size-3.5" />
      </button>
    </div>
  )
}

function BuiltinChip({
  rule,
  highlighted,
  chipRef,
  onRemove,
}: {
  rule: ParsedRule
  highlighted: boolean
  chipRef?: RefObject<HTMLElement | null>
  onRemove: () => void
}) {
  return (
    <span
      ref={chipRef as RefObject<HTMLSpanElement>}
      className={cn(
        'inline-flex h-6 items-center gap-0.5 rounded-md pl-2 pr-0.5 text-[11.5px] transition-colors',
        highlighted
          ? 'bg-primary-soft text-foreground ring-1 ring-primary/50'
          : 'bg-secondary text-fg-2 hover:bg-secondary-hover hover:text-foreground',
      )}
    >
      <span className="font-mono">{rule.value}</span>
      <button
        type="button"
        onClick={onRemove}
        aria-label={`删除 ${rule.value}`}
        title="删除该内置域名"
        className="grid size-4 place-items-center rounded text-faint transition-colors hover:bg-destructive-soft hover:text-destructive"
      >
        <X className="size-3" />
      </button>
    </span>
  )
}

function AddRuleForm({ target, onAdded }: { target: string; onAdded: (raw: string) => void }) {
  const { runBusy, refresh } = useStore()
  const [kind, setKind] = useState<RuleKind>('suffix')
  const [value, setValue] = useState('')
  const [err, setErr] = useState('')
  const [adding, setAdding] = useState(false)
  const meta = ADD_KINDS.find((k) => k.value === kind)!

  const submit = async (e: FormEvent) => {
    e.preventDefault()
    if (adding) return
    const raw = value.trim()
    const v = kind === 'compat' ? raw : raw.toLowerCase()
    if (!v) {
      setErr(
        kind === 'compat'
          ? '请输入 Mihomo 规则或 Sing-box JSON'
          : kind === 'suffix' || kind === 'domain'
            ? '请输入域名'
            : kind === 'keyword'
              ? '请输入关键词'
              : kind === 'cidr'
                ? '请输入 IPv4 网段，如 1.2.3.0/24'
                : '请输入分类名',
      )
      return
    }
    if (kind !== 'compat' && (v.includes(',') || v.includes('\n'))) {
      setErr('值中不能包含逗号或换行')
      return
    }
    const spec = kind === 'compat' ? raw : `${kind},${v},${target}`
    setErr('')
    setAdding(true)
    try {
      const r = await runBusy(() => api.addRule(spec))
      if (!r.ok) {
        setErr(r.error ?? '保存失败')
        return
      }
      const summary = kind === 'compat' ? raw.replace(/\s+/g, ' ').slice(0, 80) : `${v} → ${groupName(target)}`
      notify(
        '已添加规则',
        r.applyError ?? `${summary}${r.report ? ` · ${r.report}` : ''}`,
        r.applyError ? 'warning' : 'success',
        4200,
      )
      setValue('')
      await refresh(['fields'])
      if (kind !== 'compat') onAdded(spec)
    } catch (e) {
      setErr(e instanceof Error ? e.message : '保存失败')
    } finally {
      setAdding(false)
    }
  }

  return (
    <div className="border-b border-line-2 bg-card-2 px-3.5 py-3">
      <form onSubmit={submit} className="flex flex-wrap items-center gap-1.5">
        <Segmented
          ariaLabel="匹配方式"
          size="sm"
          value={kind}
          options={ADD_KINDS.map((k) => ({ value: k.value, label: k.label }))}
          onChange={(v) => {
            setKind(v)
            setErr('')
          }}
        />
        <div className="flex min-w-[200px] flex-1 items-center gap-1.5">
          <Input value={value} onChange={(e) => setValue(e.target.value)} placeholder={meta.ph} className="h-7 flex-1 font-mono text-xs" />
          <Button size="sm" variant="default" type="submit" disabled={adding}>
            <Plus className="size-3.5" /> {adding ? '添加中…' : kind === 'compat' ? '添加规则' : `添加到${groupName(target)}`}
          </Button>
        </div>
      </form>
      <p className={cn('mt-1.5 text-[11px] leading-snug', err ? 'text-destructive' : 'text-muted-foreground')}>{err || meta.hint}</p>
    </div>
  )
}

function SimpleAddList({
  title,
  rows,
  placeholder,
  hint,
  addLabel,
  onAdd,
  onRemove,
  highlight,
}: {
  title: string
  rows: string[]
  placeholder: string
  hint: string
  addLabel: string
  onAdd: (v: string) => Promise<api.SaveResult>
  onRemove: (row: string) => void
  highlight: string | null
}) {
  const { runBusy, refresh } = useStore()
  const [value, setValue] = useState('')
  const [err, setErr] = useState('')
  const [adding, setAdding] = useState(false)

  const submit = async (e: FormEvent) => {
    e.preventDefault()
    if (adding) return
    const v = value.trim()
    if (!v) return setErr('请输入内容')
    setErr('')
    setAdding(true)
    try {
      const r = await runBusy(() => onAdd(v))
      if (!r.ok) {
        setErr(r.error ?? '保存失败')
        return
      }
      notify(`已保存 ${title}`, r.applyError ?? v, r.applyError ? 'warning' : 'success')
      setValue('')
      await refresh(['fields'])
    } catch (e) {
      setErr(e instanceof Error ? e.message : '保存失败')
    } finally {
      setAdding(false)
    }
  }

  return (
    <>
      <div className="border-b border-line-2 px-3.5 py-2.5">
        <span className="text-[11px] font-semibold uppercase tracking-[.045em] text-muted-foreground">
          {title}
          <span className="ml-1.5 font-mono font-normal normal-case tracking-normal text-faint">{rows.length}</span>
        </span>
      </div>
      {rows.map((row) => (
        <div
          key={row}
          className={cn(
            'group/row flex h-9 items-center gap-2 border-b border-line-2 px-3.5 transition-colors last:border-b-0 hover:bg-card-2',
            highlight === row && 'bg-primary-soft shadow-[inset_2px_0_0_var(--accent)]',
          )}
        >
          <span className="min-w-0 flex-1 truncate font-mono text-[12px] text-fg-2">{row}</span>
          <button
            type="button"
            onClick={() => onRemove(row)}
            aria-label={`删除 ${row}`}
            title="删除"
            className="grid size-6 shrink-0 place-items-center rounded-md text-faint opacity-0 transition-[opacity,background-color,color] hover:bg-destructive-soft hover:text-destructive group-hover/row:opacity-100 focus-visible:opacity-100"
          >
            <Trash2 className="size-3.5" />
          </button>
        </div>
      ))}
      <form onSubmit={submit} className="border-b border-line-2 bg-card-2 px-3.5 py-3">
        <div className="flex items-center gap-1.5">
          <Input value={value} onChange={(e) => setValue(e.target.value)} placeholder={placeholder} className="h-7 flex-1 font-mono text-xs" />
          <Button size="sm" variant="default" type="submit" disabled={adding}>
            <Plus className="size-3.5" /> {adding ? '添加中…' : addLabel}
          </Button>
        </div>
        <p className={cn('mt-1.5 text-[11px] leading-snug', err ? 'text-destructive' : 'text-muted-foreground')}>{err || hint}</p>
      </form>
    </>
  )
}