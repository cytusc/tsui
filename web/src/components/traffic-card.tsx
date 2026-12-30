import { TrafficChart } from '@/components/traffic-chart'
import { Badge } from '@/components/ui/badge'
import { ListCard, ListHead } from '@/components/ui/card'
import { bytes, bytesShort, useStore } from '@/lib/store'

export function TrafficCard() {
  const { online, rates, rateHistory } = useStore()
  const peakDown = rateHistory.length ? Math.max(...rateHistory.map((r) => r.down)) : 0

  return (
    <ListCard>
      <ListHead>
        实时流量
        <span className="ml-auto flex items-center gap-1.5 font-normal">
          <Badge plain className="bg-primary-soft font-mono text-primary">↓ {bytes(rates.down)}/s</Badge>
          <Badge plain className="bg-green-soft font-mono text-green">↑ {bytes(rates.up)}/s</Badge>
        </span>
      </ListHead>
      <div className="relative px-2.5 pb-1 pt-2.5">
        <TrafficChart data={rateHistory} height={132} />
        {!rateHistory.length && (
          <span className="absolute inset-0 grid place-items-center pb-2 text-xs text-muted-foreground">{online ? '正在采集流量…' : '等待内核在线'}</span>
        )}
      </div>
      <div className="flex items-center justify-between px-3.5 pb-2.5 pt-1 text-[11.5px] text-muted-foreground">
        <span>{rateHistory.length > 0 ? `近 ${rateHistory.length} 次采样` : '等待采样'}</span>
        <span className="font-mono">峰值 ↓ <span className="text-fg-2">{bytesShort(peakDown)}/s</span></span>
      </div>
    </ListCard>
  )
}
