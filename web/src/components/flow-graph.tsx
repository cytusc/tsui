import { Fragment, useCallback, useLayoutEffect, useRef, useState } from 'react'
import { Monitor, Waypoints } from 'lucide-react'
import { Dot } from '@/components/chrome'
import type { HostDevice } from '@/lib/api'
import { cn } from '@/lib/utils'

export interface FlowTarget {
  key: string
  label: string
  color: string
  queries: number
  sub: string
}

/** 一次请求脉冲：哪个设备（颜色）正在命中哪个分流去向。 */
export interface FlowPulse {
  id: string
  targetKey: string
  deviceId: string
  color: string
}

/** 设备固定配色：同一设备始终同色，使用较柔和的冷色系避免大面积红色高亮。 */
const DEVICE_COLORS = ['#60a5fa', '#2dd4bf', '#a78bfa', '#fbbf24', '#f472b6', '#34d399', '#38bdf8', '#fb923c']
export const deviceColor = (index: number) => DEVICE_COLORS[Math.max(0, index) % DEVICE_COLORS.length]

interface FlowGraphProps {
  wholeHome: boolean
  devices: HostDevice[]
  localTun: string
  online: boolean
  modeLabel: string
  host: string
  version?: string
  targets: FlowTarget[]
  idleHint?: string
  pulses: FlowPulse[]
  meta: string
  lanText?: string
  activeExit?: string
  fmt: (n: number) => string
}

interface Geo {
  incoming: { id: string; d: string }[]
  outgoing: { id: string; d: string }[]
  pinIn: { x: number; y: number } | null
  pinOut: { x: number; y: number } | null
}

const EMPTY_GEO: Geo = { incoming: [], outgoing: [], pinIn: null, pinOut: null }

function tint(hex: string, alpha: number): string {
  const n = parseInt(hex.replace('#', ''), 16)
  return `rgba(${(n >> 16) & 255}, ${(n >> 8) & 255}, ${n & 255}, ${alpha})`
}

const deviceKey = (d: HostDevice) => d.mac || d.ip

/**
 * 导流链路图：左侧接入设备、中间网关、右侧分流规则去向都是独立节点，
 * 通过 SVG 贝塞尔曲线连接，光点沿曲线流动表示数据流向。
 */
export function FlowGraph({
  wholeHome,
  devices,
  localTun,
  online,
  modeLabel,
  host,
  version,
  targets,
  idleHint,
  pulses,
  meta,
  lanText,
  activeExit,
  fmt,
}: FlowGraphProps) {
  const canvasRef = useRef<HTMLDivElement>(null)
  const gateRef = useRef<HTMLDivElement>(null)
  const leftListRef = useRef<HTMLDivElement>(null)
  const deviceEls = useRef(new Map<string, HTMLDivElement>())
  const targetEls = useRef(new Map<string, HTMLDivElement>())
  const rafRef = useRef(0)
  const [geo, setGeo] = useState<Geo>(EMPTY_GEO)

  const keySig = targets.map((t) => t.key).join('|')
  const deviceSig = `${wholeHome ? '1' : '0'}|${wholeHome ? devices.map(deviceKey).join(',') : 'local'}`

  const measure = useCallback(() => {
    const canvas = canvasRef.current
    const gate = gateRef.current
    if (!canvas || !gate) return
    const cr = canvas.getBoundingClientRect()
    const gr = gate.getBoundingClientRect()
    if (!cr.width || !gr.width) return
    const inX = gr.left - cr.left
    const outX = gr.right - cr.left
    const gy = gr.top - cr.top + gr.height / 2
    const incoming: Geo['incoming'] = []
    const outgoing: Geo['outgoing'] = []
    const listRect = wholeHome ? leftListRef.current?.getBoundingClientRect() : undefined
    deviceEls.current.forEach((el, id) => {
      const r = el.getBoundingClientRect()
      if (!r.width) return
      let top = r.top
      let bottom = r.bottom
      if (listRect) {
        top = Math.max(top, listRect.top)
        bottom = Math.min(bottom, listRect.bottom)
      }
      if (bottom - top < 10) return
      const x1 = r.right - cr.left
      const y1 = (top + bottom) / 2 - cr.top
      if (x1 >= inX - 4) return
      const dx = Math.max(26, (inX - x1) * 0.55)
      const d = `M ${x1.toFixed(1)} ${y1.toFixed(1)} C ${(x1 + dx).toFixed(1)} ${y1.toFixed(1)}, ${(inX - dx).toFixed(1)} ${gy.toFixed(1)}, ${inX.toFixed(1)} ${gy.toFixed(1)}`
      incoming.push({ id, d })
    })
    targetEls.current.forEach((el, id) => {
      const r = el.getBoundingClientRect()
      if (!r.width) return
      const x2 = r.left - cr.left
      const y2 = r.top - cr.top + r.height / 2
      if (x2 <= outX + 4) return
      const dx = Math.max(28, (x2 - outX) * 0.55)
      const d = `M ${outX.toFixed(1)} ${gy.toFixed(1)} C ${(outX + dx).toFixed(1)} ${gy.toFixed(1)}, ${(x2 - dx).toFixed(1)} ${y2.toFixed(1)}, ${x2.toFixed(1)} ${y2.toFixed(1)}`
      outgoing.push({ id, d })
    })
    setGeo({ incoming, outgoing, pinIn: { x: inX, y: gy }, pinOut: { x: outX, y: gy } })
  }, [wholeHome])

  useLayoutEffect(() => {
    const canvas = canvasRef.current
    if (!canvas) return
    const schedule = () => {
      cancelAnimationFrame(rafRef.current)
      rafRef.current = requestAnimationFrame(measure)
    }
    schedule()
    const ro = new ResizeObserver(schedule)
    ro.observe(canvas)
    window.addEventListener('resize', schedule)
    document.fonts?.ready.then(schedule).catch(() => {})
    return () => {
      cancelAnimationFrame(rafRef.current)
      ro.disconnect()
      window.removeEventListener('resize', schedule)
    }
  }, [measure, keySig, deviceSig])

  const scrollMeasure = () => {
    cancelAnimationFrame(rafRef.current)
    rafRef.current = requestAnimationFrame(measure)
  }

  const targetPath = new Map(geo.outgoing.map((o) => [o.id, o.d]))
  const devicePath = new Map(geo.incoming.map((e) => [e.id, e.d]))
  const deviceIds = wholeHome ? devices.map(deviceKey) : ['local']
  const incoming = geo.incoming.filter((e) => deviceIds.includes(e.id))
  const targetPaths = targets.flatMap((t) => {
    const d = targetPath.get(t.key)
    return d ? [{ key: t.key, d }] : []
  })
  const hitStyle = (color: string) => ({
    borderColor: tint(color, 0.38),
    backgroundColor: tint(color, 0.055),
    boxShadow: `0 0 0 2px ${tint(color, 0.07)}, 0 8px 20px -16px ${tint(color, 0.5)}`,
  })

  return (
    <div className="overflow-x-auto">
      <div ref={canvasRef} className="relative min-w-[860px] px-4 pb-4 pt-2 sm:px-5">
        <div className="flex items-stretch">
          {/* 接入设备 */}
          <div className="flex w-[208px] flex-none flex-col">
            <div className="flex h-5 items-center gap-1.5 text-[11.5px] text-muted-foreground">
              <span className="grid size-5 place-items-center rounded-md bg-secondary text-fg-2">
                <Monitor size={12} strokeWidth={1.8} />
              </span>
              接入设备
              <span className="ml-auto font-mono text-[10.5px] text-faint">
                {wholeHome ? `${devices.length} 台` : '本机'}
              </span>
            </div>

            <div className="flex flex-1 flex-col justify-center">
            {wholeHome ? (
              devices.length > 0 ? (
                <div
                  ref={leftListRef}
                  onScroll={scrollMeasure}
                  className="-mr-1.5 flex max-h-[496px] flex-col gap-2 overflow-y-auto pb-0.5 pr-1.5"
                >
                  {devices.map((d, i) => {
                    const id = deviceKey(d)
                    const color = deviceColor(i)
                    const hit = pulses.some((p) => p.deviceId === id)
                    return (
                      <div
                        key={id}
                        ref={(el) => {
                          if (el) deviceEls.current.set(id, el)
                          else deviceEls.current.delete(id)
                        }}
                        className="flex h-[52px] flex-none items-center gap-2.5 rounded-xl border border-line bg-card px-3 shadow-[0_1px_2px_rgba(20,22,30,.04)] transition-[border-color,box-shadow] duration-300"
                        style={hit ? hitStyle(color) : undefined}
                        title={d.mac ? `${d.ip} · ${d.mac}` : d.ip}
                      >
                        <span className="relative grid size-7 flex-none place-items-center rounded-lg bg-secondary text-fg-2">
                          <Monitor size={14} strokeWidth={1.7} />
                          <span
                            className="absolute -bottom-0.5 -right-0.5 size-2.5 rounded-full border-2 border-card"
                            style={{ background: color }}
                          />
                        </span>
                        <div className="min-w-0 flex-1">
                          <div className="truncate font-mono text-[12px] font-semibold leading-4 text-foreground">
                            {d.ip}
                          </div>
                          {d.mac && (
                            <div className="truncate font-mono text-[10px] leading-3.5 text-faint">{d.mac}</div>
                          )}
                        </div>
                      </div>
                    )
                  })}
                </div>
              ) : (
                <div className="flex h-[132px] flex-col items-center justify-center rounded-xl border border-dashed border-line px-3 text-center text-[11.5px] leading-relaxed text-muted-foreground">
                  {online ? '暂未发现局域网设备上线' : '等待内核在线'}
                  {lanText && <span className="mt-1 font-mono text-[10.5px] text-faint">{lanText}</span>}
                </div>
              )
            ) : (
              <div
                ref={(el) => {
                  if (el) deviceEls.current.set('local', el)
                  else deviceEls.current.delete('local')
                }}
                className="flex h-[60px] items-center gap-2.5 rounded-xl border border-line bg-card px-3 shadow-[0_1px_2px_rgba(20,22,30,.04)] transition-[border-color,box-shadow] duration-300"
                style={pulses.some((p) => p.deviceId === 'local') ? hitStyle(deviceColor(0)) : undefined}
              >
                <span className="relative grid size-8 flex-none place-items-center rounded-lg bg-secondary text-fg-2">
                  <Monitor size={15} strokeWidth={1.7} />
                  <span
                    className="absolute -bottom-0.5 -right-0.5 size-2.5 rounded-full border-2 border-card"
                    style={{ background: deviceColor(0) }}
                  />
                </span>
                <div className="min-w-0 flex-1">
                  <div className="text-[12.5px] font-semibold leading-4">本机</div>
                  <div className="mt-0.5 truncate font-mono text-[10.5px] text-muted-foreground">TUN {localTun}</div>
                </div>
              </div>
            )}

            <div className="mt-2.5 flex min-w-0 items-center gap-1.5 text-[11px] text-muted-foreground">
              <Dot tone={online ? 'ok' : 'idle'} className="flex-none" />
              <span className="truncate">{meta}</span>
            </div>
            </div>
          </div>

          <div className="w-[60px] flex-none" aria-hidden="true" />

          {/* 网关 */}
          <div className="flex w-[184px] flex-none flex-col">
            <div className="h-5" aria-hidden="true" />
            <div className="flex flex-1 items-center justify-center">
            <div
              ref={gateRef}
              className="flex w-full flex-col items-center rounded-xl border border-line bg-card px-2.5 py-3.5 text-center shadow-[0_2px_10px_rgba(20,22,30,.06)] ring-1 ring-primary/15"
            >
              <span className="grid size-9 place-items-center rounded-lg bg-foreground text-background">
                <svg viewBox="0 0 24 24" width="20" height="20" aria-hidden="true">
                  <path d="M4 6.5h16M12 6.5v12" fill="none" stroke="currentColor" strokeWidth="2.1" strokeLinecap="round" />
                </svg>
              </span>
              <div className="mt-2 text-[13px] font-semibold">TSUI 网关</div>
              <div className="mt-0.5 flex items-center gap-1.5 text-[11.5px] text-muted-foreground">
                <Dot tone={online ? 'ok' : 'err'} /> {modeLabel}
              </div>
              <div className="mt-1 max-w-full truncate font-mono text-[10.5px] text-faint" title={host}>
                {host}
                {version ? ` · v${version}` : ''}
              </div>
            </div>
            </div>
          </div>

          <div className="w-[88px] flex-none" aria-hidden="true" />

          {/* 分流规则去向 */}
          <div className="flex min-w-0 flex-1 flex-col">
            <div className="flex h-5 items-center gap-1.5 text-[11.5px] text-muted-foreground">
              <span className="grid size-5 place-items-center rounded-md bg-primary-soft text-primary">
                <Waypoints size={12} strokeWidth={1.8} />
              </span>
              分流规则去向
              <span className="ml-auto font-mono text-[10.5px] text-faint">
                {targets.length ? `${targets.length} 个命中 · 按查询量` : idleHint ? '最近无命中' : '等待决策'}
              </span>
            </div>

            <div className="flex flex-1 flex-col justify-center">
            {targets.length > 0 ? (
              <div className="flex flex-col gap-2">
                {targets.map((t) => {
                  const pulseColor = pulses.find((p) => p.targetKey === t.key)?.color
                  return (
                    <div
                      key={t.key}
                      ref={(el) => {
                        if (el) targetEls.current.set(t.key, el)
                        else targetEls.current.delete(t.key)
                      }}
                      className={cn(
                        'flex h-[48px] items-center gap-2.5 rounded-xl border border-line bg-card px-3 transition-[border-color,box-shadow,background-color] duration-300',
                        pulseColor && 'bg-card-2',
                      )}
                      style={pulseColor ? hitStyle(pulseColor) : undefined}
                      title={`${t.label} · ${t.queries} 次查询 · ${t.sub}`}
                    >
                      <span
                        className="size-2 flex-none rounded-full"
                        style={{ background: t.color, boxShadow: `0 0 0 3px ${tint(t.color, 0.16)}` }}
                      />
                      <div className="min-w-0 flex-1">
                        <div className="truncate text-[12.5px] font-medium leading-4 text-foreground">{t.label}</div>
                        <div className="truncate font-mono text-[10.5px] leading-4 text-muted-foreground">{t.sub}</div>
                      </div>
                      <span className="flex-none font-mono text-[11px] tabular-nums text-muted-foreground">
                        {fmt(t.queries)} 次
                      </span>
                    </div>
                  )
                })}
              </div>
            ) : (
              <div className="flex h-[132px] items-center justify-center rounded-xl border border-dashed border-line px-3 text-center text-[11.5px] text-muted-foreground">
                {online ? (idleHint ?? `尚未收到域名决策 · 默认出口 ${activeExit ?? '—'}`) : '等待内核在线'}
              </div>
            )}
            </div>
          </div>
        </div>

        {/* 连接线：细虚线、统一中性灰，颜色只由请求光点携带 */}
        <svg className="pointer-events-none absolute inset-0 z-[1] h-full w-full" aria-hidden="true">
          {incoming.map((e) => (
            <path
              key={e.id}
              d={e.d}
              fill="none"
              stroke="var(--muted)"
              strokeOpacity={0.42}
              strokeWidth={1.25}
              strokeDasharray="3 4"
              strokeLinecap="round"
            />
          ))}
          {targetPaths.map((t) => (
            <path
              key={t.key}
              d={t.d}
              fill="none"
              stroke="var(--muted)"
              strokeOpacity={0.42}
              strokeWidth={1.25}
              strokeDasharray="3 4"
              strokeLinecap="round"
            />
          ))}
          {geo.pinIn && <circle cx={geo.pinIn.x} cy={geo.pinIn.y} r={2.2} fill="var(--muted)" fillOpacity={0.5} />}
          {geo.pinOut && <circle cx={geo.pinOut.x} cy={geo.pinOut.y} r={2.2} fill="var(--muted)" fillOpacity={0.5} />}
        </svg>

        {/* 请求光点：设备色小光点带柔和光晕，沿细虚线从设备穿过网关落到命中规则 */}
        <div className="pointer-events-none absolute inset-0 z-[2]" aria-hidden="true">
          {pulses.map((p) => {
            const dIn = devicePath.get(p.deviceId)
            const dOut = targetPath.get(p.targetKey)
            if (!dIn || !dOut) return null
            return (
              <Fragment key={p.id}>
                <span
                  className="flow-dot-run"
                  style={{
                    color: p.color,
                    offsetPath: `path("${dIn}")`,
                    animationDuration: '0.8s',
                    animationDelay: '0s',
                  }}
                />
                <span
                  className="flow-dot-run"
                  style={{
                    color: p.color,
                    offsetPath: `path("${dOut}")`,
                    animationDuration: '0.95s',
                    animationDelay: '0.62s',
                  }}
                />
              </Fragment>
            )
          })}
        </div>
      </div>
    </div>
  )
}