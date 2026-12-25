import type { Fields } from './model'

/** route.rules 单条规则的 target（与 Rules.tsx 的 parseRule 同规则：`value,target` 或 `kind,value,target`）。 */
function ruleTarget(raw: string): string {
  const parts = raw.split(',').map((s) => s.trim())
  if (parts.length === 2) return parts[1]
  if (parts.length >= 3) return parts[parts.length - 1]
  return ''
}

const PROVIDER_PREFIX = 'list,https://raw.githubusercontent.com/MetaCubeX/meta-rules-dat/meta/geo/geosite/'

/**
 * 面板保存排序后会把 route.rules 按分组目标重写成连续块（TOML 中越靠后优先级越高）。
 * 若每个目标恰好只连续出现一段，直接按块反推优先级；历史手写配置（目标交错）返回 null。
 */
function blockOrder(fields: Pick<Fields, 'route_rules'>): string[] | null {
  const blocks: string[] = []
  const seen = new Set<string>()
  let prev = ''
  for (const raw of fields.route_rules) {
    const target = ruleTarget(raw)
    if (target === prev) continue
    if (seen.has(target)) return null
    seen.add(target)
    prev = target
    blocks.push(target)
  }
  return blocks.reverse()
}

function legacyOrder(fields: Pick<Fields, 'route_rules' | 'lanes'>): string[] {
  // 已按目标分块（例如家里云网关没有侧车 order 时）：块顺序本身就是优先级，避免旧推断把直连插到中间。
  const blocks = blockOrder(fields)
  if (blocks) {
    const known = knownGroups(fields)
    const ids = blocks.filter((id) => id !== 'proxy' && known.has(id))
    const missing = [...known].filter((id) => id !== 'proxy' && !ids.includes(id))
    const di = ids.indexOf('direct')
    if (missing.length > 0) {
      if (di >= 0) ids.splice(di, 0, ...missing)
      else ids.push(...missing)
    }
    if (!ids.includes('direct')) ids.push('direct')
    return ids
  }

  const ids: string[] = []
  const seen = new Set<string>()
  const providers = fields.route_rules.filter((rule) => rule.startsWith(PROVIDER_PREFIX))
  for (const raw of providers.reverse()) {
    const target = ruleTarget(raw)
    if ((!Object.hasOwn(fields.lanes, target) && target !== 'block') || seen.has(target)) continue
    seen.add(target)
    ids.push(target)
    if (target === 'block') {
      seen.add('direct')
      ids.push('direct')
    }
  }
  for (const raw of fields.route_rules) {
    const t = ruleTarget(raw)
    if ((t === 'direct' || t === 'block' || t === 'reject' || t in fields.lanes) && !seen.has(t)) {
      seen.add(t)
      ids.push(t)
    }
  }
  const missing = Object.keys(fields.lanes).filter((id) => !seen.has(id))
  const di = ids.indexOf('direct')
  if (di >= 0) ids.splice(di, 0, ...missing)
  else ids.push(...missing)
  if (!ids.includes('direct')) ids.push('direct')
  return ids
}

function knownGroups(fields: Pick<Fields, 'route_rules' | 'lanes'>): Set<string> {
  const ids = new Set<string>(Object.keys(fields.lanes))
  ids.add('direct')
  for (const raw of fields.route_rules) {
    const target = ruleTarget(raw)
    if (target === 'block' || target === 'reject') ids.add(target)
  }
  return ids
}

/**
 * 分流组优先级顺序（从上到下）。
 *
 * 面板拖动排序后后端会把完整顺序（含 `domestic`）保存在侧车元数据里，配置里的
 * route.rules 也会按同一顺序重写成连续分组；此处优先采用已保存顺序，让自建组、
 * 直接覆盖组与「国内直连」的位置都能稳定保留。尚无排序记录时沿用旧的配置推断。
 * 「漏网之鱼」(proxy) 固定在列表末尾，不参与排序。
 */
export function groupOrder(
  fields: Pick<Fields, 'route_rules' | 'lanes'> & { group_order?: string[] },
): string[] {
  const known = knownGroups(fields)
  const saved = (fields.group_order ?? []).filter((id) => id !== 'proxy' && (known.has(id) || id === 'domestic'))
  if (saved.length > 0) {
    const ids: string[] = []
    const seen = new Set<string>()
    for (const id of saved) {
      if (seen.has(id)) continue
      seen.add(id)
      ids.push(id)
    }
    const missing = [...known].filter((id) => id !== 'proxy' && !seen.has(id))
    const di = ids.indexOf('direct')
    if (di >= 0) ids.splice(di, 0, ...missing)
    else ids.push(...missing)
    if (!ids.includes('direct')) ids.push('direct')
    if (!ids.includes('domestic')) {
      const ni = ids.indexOf('non-cn')
      if (ni >= 0) ids.splice(ni, 0, 'domestic')
      else {
        const directIndex = ids.indexOf('direct')
        if (directIndex >= 0) ids.splice(directIndex, 0, 'domestic')
        else ids.push('domestic')
      }
    }
    return ids
  }

  const ids = legacyOrder(fields)
  const ni = ids.indexOf('non-cn')
  const di = ids.indexOf('direct')
  if (ni >= 0) ids.splice(ni, 0, 'domestic')
  else if (di >= 0) ids.splice(di, 0, 'domestic')
  else ids.push('domestic')
  if (!ids.includes('direct')) ids.push('direct')
  return ids
}

/**
 * 把状态里的分组（只含代理分组，不含直连 / 去广告）按规则页的顺序排好。
 * 不在顺序里的分组（刚建好、规则还没写入等）保持原有相对顺序排到最后。
 */
export function sortLanesByGroupOrder<T extends { name: string }>(
  lanes: readonly T[],
  fields: (Pick<Fields, 'route_rules' | 'lanes'> & { group_order?: string[] }) | null | undefined,
): T[] {
  if (!fields || lanes.length < 2) return lanes.slice()
  const order = groupOrder(fields)
  const rank = new Map(order.map((id, i) => [id, i]))
  const tail = order.length + 1
  return lanes.slice().sort((a, b) => (rank.get(a.name) ?? tail) - (rank.get(b.name) ?? tail))
}