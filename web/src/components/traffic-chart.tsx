import { useId } from 'react'
import type { Rates } from '@/lib/store'

/** 双线面积趋势图（Catmull-Rom 平滑）：下行主色 + 面积，上行绿色细线，末端圆点标出当前值。 */
export function TrafficChart({ data, height = 132 }: { data: Rates[]; height?: number }) {
  const gid = useId().replace(/[:]/g, '')
  const W = 360
  const H = height
  const pad = 9
  const pts = data.length ? data : [{ down: 0, up: 0 }]
  const peak = Math.max(1, ...pts.map((p) => Math.max(p.down, p.up)))
  const top = peak * 1.2
  const stepX = W / Math.max(1, pts.length - 1)
  const x = (i: number) => (pts.length === 1 ? W - 4 : i * stepX)
  const y = (v: number) => H - pad - (v / top) * (H - pad * 2)

  const curve = (key: 'down' | 'up') => {
    const p = pts.map((v, i) => [x(i), y(v[key])] as const)
    if (p.length < 2) return ''
    let d = `M ${p[0][0].toFixed(1)} ${p[0][1].toFixed(1)}`
    for (let i = 0; i < p.length - 1; i++) {
      const p0 = p[i - 1] ?? p[i]
      const p1 = p[i]
      const p2 = p[i + 1]
      const p3 = p[i + 2] ?? p2
      const c1x = p1[0] + (p2[0] - p0[0]) / 6
      const c1y = p1[1] + (p2[1] - p0[1]) / 6
      const c2x = p2[0] - (p3[0] - p1[0]) / 6
      const c2y = p2[1] - (p3[1] - p1[1]) / 6
      d += ` C ${c1x.toFixed(1)} ${c1y.toFixed(1)}, ${c2x.toFixed(1)} ${c2y.toFixed(1)}, ${p2[0].toFixed(1)} ${p2[1].toFixed(1)}`
    }
    return d
  }

  const down = curve('down')
  const up = curve('up')
  const last = pts.length - 1
  const lx = x(last)

  return (
    <svg viewBox={`0 0 ${W} ${H}`} preserveAspectRatio="none" className="block h-[132px] w-full overflow-visible" role="img" aria-label="上下行速率趋势">
      <defs>
        <linearGradient id={`${gid}d`} x1="0" y1="0" x2="0" y2="1">
          <stop offset="0%" stopColor="var(--accent)" stopOpacity="0.22" />
          <stop offset="100%" stopColor="var(--accent)" stopOpacity="0" />
        </linearGradient>
        <linearGradient id={`${gid}u`} x1="0" y1="0" x2="0" y2="1">
          <stop offset="0%" stopColor="var(--green)" stopOpacity="0.14" />
          <stop offset="100%" stopColor="var(--green)" stopOpacity="0" />
        </linearGradient>
      </defs>
      {[0.25, 0.5, 0.75].map((f) => (
        <line key={f} x1="0" x2={W} y1={H * f} y2={H * f} stroke="var(--line-2)" strokeDasharray="2 4" vectorEffect="non-scaling-stroke" />
      ))}
      {pts.length > 1 && <path d={`${up} L ${W} ${H} L 0 ${H} Z`} fill={`url(#${gid}u)`} />}
      {pts.length > 1 && <path d={`${down} L ${W} ${H} L 0 ${H} Z`} fill={`url(#${gid}d)`} />}
      {pts.length > 1 && (
        <>
          <path d={up} fill="none" stroke="var(--green)" strokeWidth="1.4" strokeLinejoin="round" strokeLinecap="round" vectorEffect="non-scaling-stroke" />
          <path d={down} fill="none" stroke="var(--accent)" strokeWidth="1.9" strokeLinejoin="round" strokeLinecap="round" vectorEffect="non-scaling-stroke" />
        </>
      )}
      <circle cx={lx} cy={y(pts[last].up)} r="2.6" fill="var(--green)" stroke="var(--card)" strokeWidth="1" vectorEffect="non-scaling-stroke" />
      <circle cx={lx} cy={y(pts[last].down)} r="3.2" fill="var(--accent)" stroke="var(--card)" strokeWidth="1" vectorEffect="non-scaling-stroke" />
    </svg>
  )
}