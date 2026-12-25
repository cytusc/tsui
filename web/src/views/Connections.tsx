import { useEffect, useMemo, useRef, useState } from 'react'
import { ArrowUpRight, Search, X } from 'lucide-react'
import { PageHead } from '@/components/chrome'
import { Badge } from '@/components/ui/badge'
import { Button } from '@/components/ui/button'
import { Banner, Empty, ListCard } from '@/components/ui/card'
import { Input } from '@/components/ui/input'
import { Segmented } from '@/components/ui/segmented'
import { useFeed, useStore } from '@/lib/store'
import type { DnsDecision } from '@/lib/model'
import { cn } from '@/lib/utils'
import type { LocateTarget } from '@/views/Rules'

type Mode = 'conns' | 'dns'
const ROW = 38
const OVERSCAN = 8
const EMPTY_DOMAINS: readonly string[] = []
const EMPTY_RECORDS: readonly DnsDecision[] = []

function remoteAddress(remote: string): string {
  const bracketed = remote.match(/^\[([^\]]+)\](?::\d+)?$/)
  if (bracketed) return bracketed[1]
  return remote.indexOf(':') === remote.lastIndexOf(':') ? remote.replace(/:\d+$/, '') : remote
}

function matchesQuery(value: unknown, query: string): boolean {
  return String(value ?? '').toLowerCase().includes(query)
}

/** 固定行高的窗口化列表：只渲染可见区上下各 8 行，700+ 连接也只更新 30 来个节点。 */
function useVirtualRows(count: number, resetKey: string, mode: Mode) {
  const scrollRef = useRef<HTMLDivElement>(null)
  const [scroll, setScroll] = useState({ top: 0, view: 600 })
  const [attached, setAttached] = useState(false)

  useEffect(() => {
    setAttached(true)
  }, [])

  useEffect(() => {
    const el = scrollRef.current
    if (!el) return
    let frame = 0
    const update = () => {
      if (frame) return
      frame = requestAnimationFrame(() => {
        frame = 0
        setScroll((prev) => {
          const next = { top: el.scrollTop, view: el.clientHeight || 600 }
          return prev.top === next.top && prev.view === next.view ? prev : next
        })
      })
    }
    update()
    el.addEventListener('scroll', update, { passive: true })
    const ro = new ResizeObserver(update)
    ro.observe(el)
    return () => {
      el.removeEventListener('scroll', update)
      ro.disconnect()
      if (frame) cancelAnimationFrame(frame)
    }
  }, [attached])

  useEffect(() => {
    const el = scrollRef.current
    if (el) el.scrollTop = 0
    setScroll({ top: 0, view: el?.clientHeight || 600 })
  }, [resetKey, mode])

  const perScreen = Math.ceil((scroll.view || 600) / ROW)
  const rawStart = Math.max(0, Math.floor(scroll.top / ROW) - OVERSCAN)
  const start = Math.min(rawStart, Math.max(0, count - perScreen))
  const end = Math.min(count, start + perScreen + OVERSCAN * 2)
  return { scrollRef, start, end }
}

/** 左侧虚拟窗口、右侧固定表头的行网格：窄屏隐藏次要列。 */
const CONN_GRID =
  'grid grid-cols-[44px_minmax(0,1fr)_12px] items-center gap-2.5 md:grid-cols-[56px_minmax(0,2.3fr)_minmax(0,1.1fr)_60px_minmax(0,1.2fr)_12px]'
const DNS_GRID =
  'grid grid-cols-[48px_minmax(0,1fr)_66px] items-center gap-2.5 md:grid-cols-[66px_minmax(0,1.4fr)_86px_minmax(0,1.3fr)_minmax(0,1.2fr)]'

export function Connections({ onLocateRule }: { onLocateRule: (target?: LocateTarget) => void }) {
  const { online, errors } = useStore()
  const { connections, names, namesEnabled, domainsByAddress } = useFeed()
  const [mode, setMode] = useState<Mode>('conns')
  const [filter, setFilter] = useState('')
  const query = filter.trim().toLowerCase()

  // 空搜索直接复用 connections 原数组；只有输入搜索词时才逐条建立匹配下标。
  const connMatches = useMemo(() => {
    if (mode !== 'conns' || !query) return null
    const matched: number[] = []
    for (let index = 0; index < connections.length; index++) {
      const connection = connections[index]
      if (
        matchesQuery(connection.proto, query) ||
        matchesQuery(connection.remote, query) ||
        matchesQuery(connection.app, query) ||
        matchesQuery(connection.pid, query) ||
        matchesQuery(connection.local, query)
      ) {
        matched.push(index)
        continue
      }
      const domains = connection.domain
        ? [connection.domain]
        : (domainsByAddress.get(remoteAddress(connection.remote).toLowerCase()) ?? EMPTY_DOMAINS)
      if (domains.some((domain) => matchesQuery(domain, query))) matched.push(index)
    }
    return matched
  }, [mode, query, connections, domainsByAddress])

  const connCount = connMatches ? connMatches.length : connections.length
  const needsDnsRows = mode === 'dns' || (mode === 'conns' && query !== '' && connCount === 0)
  const dnsRows = useMemo<readonly DnsDecision[]>(() => {
    if (!needsDnsRows) return EMPTY_RECORDS
    if (!query) return names
    return names.filter((record) => {
      const { type, name, verdict, by, addrs } = record
      return [type, name, verdict, by, ...addrs].some((value) => matchesQuery(value, query))
    })
  }, [needsDnsRows, query, names])
  const dnsEmptyText = namesEnabled === false ? '开启域名智能分流后可查看决策记录' : '等待新的 DNS 决策'

  const count = mode === 'conns' ? connCount : dnsRows.length
  // 统计数据只随列表数据变化，滚动虚拟窗口时不能重新遍历全部连接。
  const tcp = useMemo(() => {
    let n = 0
    for (const connection of connections) if (connection.proto === 'tcp') n++
    return n
  }, [connections])
  const direct = useMemo(() => {
    let n = 0
    for (const record of names) if (record.verdict === 'direct') n++
    return n
  }, [names])
  const connMeta = `${connections.length} 条 · TCP ${tcp} · UDP ${connections.length - tcp}`
  const dnsMeta = `${names.length} 条 · 直连 ${direct} · 中继 ${names.length - direct}`
  const meta = query ? `匹配 ${count} 条` : mode === 'conns' ? connMeta : dnsMeta

  const { scrollRef, start, end } = useVirtualRows(count, `${mode}|${query}`, mode)

  const err = mode === 'conns' ? errors.connections || errors.names : errors.names
  const searchPlaceholder = mode === 'dns' ? '搜索域名、地址或规则' : '搜索域名、地址、应用或 PID'

  return (
    <div className="animate-page-in page-fill mx-auto flex w-full max-w-[1160px] flex-col gap-2.5">
      <PageHead hint="查看内核连接和最近 DNS 决策 · 每秒刷新" />

      <ListCard className="flex min-h-0 flex-1 flex-col">
        <div className="flex flex-none flex-wrap items-center gap-2 border-b border-line-2 bg-card px-3 py-2">
          <Segmented
            ariaLabel="数据源"
            size="sm"
            value={mode}
            options={[
              { value: 'conns', label: '内核连接' },
              { value: 'dns', label: 'DNS 决策' },
            ]}
            onChange={(v) => setMode(v)}
          />
          <div className="relative order-first min-w-0 flex-1 basis-full sm:order-none sm:max-w-[340px] sm:basis-auto">
            <Search className="pointer-events-none absolute left-2.5 top-1/2 size-3.5 -translate-y-1/2 text-muted-foreground" />
            <Input
              aria-label="搜索连接与 DNS 决策"
              value={filter}
              onChange={(e) => setFilter(e.target.value)}
              placeholder={searchPlaceholder}
              className="h-8 pl-8 pr-8 text-xs"
            />
            {filter && (
              <button
                type="button"
                aria-label="清除搜索"
                onClick={() => setFilter('')}
                className="absolute right-1 top-1/2 grid size-6 -translate-y-1/2 place-items-center rounded-md text-muted-foreground hover:bg-secondary hover:text-foreground"
              >
                <X className="size-3.5" />
              </button>
            )}
          </div>
          <span className="ml-auto flex items-center gap-2.5 whitespace-nowrap font-mono text-[11.5px] text-muted-foreground">
            {online && !err && (
              <span className="hidden items-center gap-1.5 text-faint sm:inline-flex">
                <span className="size-1.5 rounded-full bg-green animate-pulse-dot" />
                每秒刷新
              </span>
            )}
            {meta}
          </span>
        </div>

        {namesEnabled === false && (
          <div className="flex-none border-b border-line-2 px-3.5 py-2 text-xs text-muted-foreground">域名智能分流已关闭。连接仍可按地址、应用或 PID 搜索。</div>
        )}
        {namesEnabled !== false && names.length === 0 && !errors.names && (
          <div className="flex-none border-b border-line-2 px-3.5 py-2 text-xs text-muted-foreground">
            {domainsByAddress.size ? '暂无新的 DNS 决策，最近的域名关联会保留约 5 分钟。' : '暂无 DNS 决策。有新的解析记录时会补充候选域名。'}
          </div>
        )}
        {err && <Banner tone="error">{mode === 'conns' && errors.connections ? errors.connections : `DNS 记录读取失败：${errors.names}`} · 显示上次结果</Banner>}

        <div className={cn('grid h-[30px] flex-none items-center gap-2.5 border-b border-line-2 bg-card-2 px-3 text-[11px] font-medium text-muted-foreground', mode === 'conns' ? CONN_GRID : DNS_GRID)}>
          {mode === 'conns' ? (
            <>
              <span>协议</span>
              <span>域名 / 远程地址</span>
              <span className="hidden md:block">应用</span>
              <span className="hidden text-right md:block">PID</span>
              <span className="hidden md:block">本地地址</span>
              <span className="sr-only">操作</span>
            </>
          ) : (
            <>
              <span>类型</span>
              <span>域名</span>
              <span>判定</span>
              <span className="hidden md:block">命中规则</span>
              <span className="hidden md:block">解析地址</span>
            </>
          )}
        </div>

        <div ref={scrollRef} className="relative min-h-0 flex-1 overflow-y-auto overflow-x-hidden">
          {count === 0 ? (
            mode === 'conns' ? (
              <Empty title={query ? '没有匹配的活动连接' : '暂无活动连接'}>
                {query && dnsRows.length > 0 && (
                  <Button size="sm" className="mt-3" onClick={() => setMode('dns')}>
                    查看 {dnsRows.length} 条匹配的 DNS 决策
                  </Button>
                )}
              </Empty>
            ) : (
              <Empty title={filter ? '没有匹配的决策记录' : dnsEmptyText} />
            )
          ) : (
            <div className="relative" style={{ height: count * ROW }}>
              <div className="absolute inset-x-0 top-0" style={{ transform: `translateY(${start * ROW}px)` }}>
                {mode === 'conns'
                  ? (connMatches
                      ? connMatches.slice(start, end).map((index) => ({ index, connection: connections[index] }))
                      : connections.slice(start, end).map((connection, offset) => ({ index: start + offset, connection }))
                    ).map(({ index, connection: c }) => {
                      const address = remoteAddress(c.remote)
                      const domains: readonly string[] = c.domain
                        ? [c.domain]
                        : (domainsByAddress.get(address.toLowerCase()) ?? EMPTY_DOMAINS)
                      // 同一 proto/remote/local/pid 可能对应多个套接字，带上原始下标保证 key 唯一。
                      const key = `${c.proto}-${c.remote}-${c.local}-${c.pid ?? ''}-${index}`
                      return (
                        <div key={key} className={cn('h-[38px] border-b border-line-2 px-3 text-[12.5px] transition-colors hover:bg-card-2', CONN_GRID)}>
                          <span className="font-mono text-[11px] uppercase text-muted-foreground">{c.proto}</span>
                          <div className="min-w-0 overflow-hidden text-ellipsis whitespace-nowrap" title={domains.length ? `${domains.join(' / ')} · ${c.remote}` : c.remote}>
                            {domains.length > 0 ? (
                              <>
                                <span className="font-medium text-foreground">{domains[0]}</span>
                                {domains.length > 1 && <span className="ml-1 text-[11px] text-faint">+{domains.length - 1}</span>}
                                <span className="ml-1.5 font-mono text-[11.5px] text-muted-foreground">{c.remote}</span>
                              </>
                            ) : (
                              <span className="font-mono text-[11.5px] text-fg-2">{c.remote}</span>
                            )}
                            {c.app && <span className="ml-1.5 text-[11px] text-muted-foreground md:hidden">· {c.app}</span>}
                          </div>
                          <span className="hidden min-w-0 overflow-hidden text-ellipsis whitespace-nowrap text-fg-2 md:block" title={c.app}>{c.app || '—'}</span>
                          <span className="hidden text-right font-mono text-[11px] tabular-nums text-muted-foreground md:block">{c.pid ?? '—'}</span>
                          <span className="hidden min-w-0 overflow-hidden text-ellipsis whitespace-nowrap font-mono text-[11px] text-muted-foreground md:block" title={c.local}>{c.local}</span>
                          <button
                            type="button"
                            onClick={() => onLocateRule({ address: c.domain || address })}
                            title="到规则页查看线索"
                            aria-label={`查看 ${c.remote} 的规则线索`}
                            className="grid size-6 place-items-center rounded-md text-faint transition-colors hover:bg-secondary hover:text-foreground"
                          >
                            <ArrowUpRight className="size-3.5" />
                          </button>
                        </div>
                      )
                    })
                  : dnsRows.slice(start, end).map((n, k) => (
                      <div key={`${n.name}-${start + k}`} className={cn('h-[38px] border-b border-line-2 px-3 text-[12.5px] transition-colors hover:bg-card-2', DNS_GRID)}>
                        <span className="font-mono text-[11px] text-muted-foreground">{n.type}</span>
                        <button
                          type="button"
                          title={`${n.name} · 到规则页定位`}
                          onClick={() => onLocateRule({ address: n.name })}
                          className="min-w-0 overflow-hidden text-ellipsis whitespace-nowrap text-left font-medium text-foreground outline-none hover:text-primary focus-visible:underline"
                        >
                          {n.name}
                        </button>
                        <span>
                          <Badge plain variant={n.verdict === 'direct' ? 'green' : 'accent'}>{n.verdict === 'direct' ? '直连' : '中继'}</Badge>
                        </span>
                        <span className="hidden min-w-0 overflow-hidden text-ellipsis whitespace-nowrap font-mono text-[11px] text-muted-foreground md:block" title={n.by}>{n.by}</span>
                        <span className="hidden min-w-0 overflow-hidden text-ellipsis whitespace-nowrap font-mono text-[11px] text-muted-foreground md:block" title={n.addrs.join('、')}>{n.addrs.join('、') || '—'}</span>
                      </div>
                    ))}
              </div>
            </div>
          )}
        </div>
      </ListCard>
    </div>
  )
}