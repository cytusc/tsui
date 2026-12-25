import { useEffect, useMemo, useRef, useState } from 'react'
import { ArrowDownToLine } from 'lucide-react'
import { PageHead } from '@/components/chrome'
import { Button } from '@/components/ui/button'
import { Empty, ListCard } from '@/components/ui/card'
import { Segmented } from '@/components/ui/segmented'
import { Switch } from '@/components/ui/switch'
import { useStore } from '@/lib/store'
import { cn } from '@/lib/utils'

type LevelFilter = 'all' | 'warn' | 'error'
type Source = 'kernel' | 'events'

function parseLine(line: { level: string; text: string }) {
  if (line.text.startsWith('[含地址')) return { level: 'mask', msg: line.text }
  return { level: line.level, msg: line.text }
}

export function Logs({ gatewayMode }: { gatewayMode: boolean }) {
  const { logs, events, gatewayTools } = useStore()
  const [level, setLevel] = useState<LevelFilter>('all')
  const [follow, setFollow] = useState(true)
  const [source, setSource] = useState<Source>('kernel')
  const box = useRef<HTMLDivElement>(null)

  const parsed = useMemo(() => logs.map((l) => ({ ...parseLine(l), raw: l.level })), [logs])
  const filtered = useMemo(
    () =>
      parsed.filter(
        (l) => level === 'all' || (level === 'warn' && (l.level === 'warn' || l.level === 'error')) || l.level === level,
      ),
    [parsed, level],
  )
  const masked = useMemo(() => parsed.filter((l) => l.level === 'mask').length, [parsed])
  const warnings = filtered.filter((l) => l.level === 'warn').length
  const errors = filtered.filter((l) => l.level === 'error').length

  useEffect(() => {
    if (follow && source === 'kernel' && box.current) box.current.scrollTop = box.current.scrollHeight
  }, [filtered.length, follow, source])

  return (
    <div className="animate-page-in page-fill mx-auto flex w-full max-w-[1160px] flex-col gap-2.5">
      <PageHead
        hint="含地址或凭据的行已隐藏 · 分享前仍请人工检查"
        actions={
          <>
            {gatewayMode && gatewayTools && (
              <Segmented
                ariaLabel="日志来源"
                size="sm"
                value={source}
                options={[
                  { value: 'kernel', label: '内核日志' },
                  { value: 'events', label: '网关事件' },
                ]}
                onChange={(v) => setSource(v)}
              />
            )}
            <Segmented
              ariaLabel="级别过滤"
              size="sm"
              value={level}
              options={[
                { value: 'all', label: '全部' },
                { value: 'warn', label: '警告+' },
                { value: 'error', label: '错误' },
              ]}
              onChange={(v) => setLevel(v)}
            />
            <label className="ml-0.5 flex cursor-pointer items-center gap-1.5 text-xs text-ctl">
              跟随最新
              <Switch aria-label="跟随最新" checked={follow} onCheckedChange={setFollow} />
            </label>
          </>
        }
      />

      <ListCard className="relative flex min-h-0 flex-1 flex-col">
        <div className="flex h-9 flex-none items-center gap-2 border-b border-line-2 bg-card px-3.5 text-[11.5px] text-muted-foreground">
          {source === 'kernel' ? (
            <>
              <span><span className="font-mono text-fg-2">{filtered.length}</span> 行</span>
              <span className="text-line">·</span>
              <span className="text-amber"><span className="font-mono">{warnings}</span> 警告</span>
              <span className="text-destructive"><span className="font-mono">{errors}</span> 错误</span>
              {masked > 0 && (
                <>
                  <span className="text-line">·</span>
                  <span>已隐藏 {masked} 行</span>
                </>
              )}
            </>
          ) : (
            <>
              <span>最近网关事件</span>
              <span className="text-line">·</span>
              <span className="font-mono">{events.length}</span>
            </>
          )}
          <span className="ml-auto inline-flex items-center gap-1.5">
            <span className={cn('size-1.5 rounded-full', follow && source === 'kernel' ? 'bg-green animate-pulse-dot' : 'bg-faint')} />
            {source === 'kernel' ? (follow ? '实时追加' : '已暂停跟随') : '事件快照'}
          </span>
        </div>

        {source === 'events' ? (
          <div className="min-h-0 flex-1 overflow-y-auto py-1">
            {events.length === 0 ? (
              <Empty title="暂无网关事件" />
            ) : (
              events.map((e, i) => (
                <div key={`${e.time}-${i}`} className="grid grid-cols-[66px_10px_minmax(0,1fr)] items-baseline gap-2.5 border-line-2 px-3.5 py-2 text-xs not-first:border-t">
                  <span className="font-mono text-[11px] text-muted-foreground">{e.time}</span>
                  <span className="size-1 self-center rounded-full bg-primary" />
                  <span className="min-w-0 text-fg-2 [overflow-wrap:anywhere]">{e.text}</span>
                </div>
              ))
            )}
          </div>
        ) : (
          <div
            ref={box}
            className="min-h-0 flex-1 overflow-y-auto bg-card py-1.5 font-mono text-[11.5px] leading-[1.7]"
            onScroll={(e) => {
              const el = e.currentTarget
              if (el.scrollHeight - el.scrollTop - el.clientHeight > 48) {
                if (follow) setFollow(false)
              } else if (!follow) {
                setFollow(true)
              }
            }}
          >
            {filtered.map((l, i) =>
              l.level === 'mask' ? (
                <div key={i} className="px-3.5 py-0.5 text-[11.5px] italic text-faint">
                  {l.msg}
                </div>
              ) : (
                <div key={i} className="grid grid-cols-[42px_minmax(0,1fr)] items-baseline gap-2 px-3.5 py-0.5 hover:bg-card-2">
                  <span
                    className={cn(
                      'text-[10px] font-semibold uppercase tracking-[.04em]',
                      l.level === 'error' ? 'text-destructive' : l.level === 'warn' ? 'text-amber' : 'text-faint',
                    )}
                  >
                    {l.level === 'error' ? 'ERR' : l.level === 'warn' ? 'WRN' : 'INF'}
                  </span>
                  <span className={cn('min-w-0 whitespace-pre-wrap [overflow-wrap:anywhere]', l.level === 'error' ? 'text-destructive' : l.level === 'warn' ? 'text-amber' : 'text-fg-2')}>
                    {l.msg}
                  </span>
                </div>
              ),
            )}
            {filtered.length === 0 && <Empty title={level === 'all' ? '暂无日志，等待内核输出' : '当前级别下没有匹配的日志'} />}
          </div>
        )}

        {!follow && source === 'kernel' && (
          <Button
            size="sm"
            variant="secondary"
            className="absolute bottom-3 right-3 z-10 shadow-pop"
            onClick={() => {
              setFollow(true)
              box.current?.scrollTo({ top: box.current.scrollHeight })
            }}
          >
            <ArrowDownToLine className="size-3.5" /> 回到最新
          </Button>
        )}
      </ListCard>
    </div>
  )
}