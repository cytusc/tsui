import * as React from 'react'
import { cn } from '@/lib/utils'

export interface SegOption<T extends string> {
  value: T
  label: React.ReactNode
  title?: string
}

interface SegmentedProps<T extends string> {
  value: T
  options: readonly SegOption<T>[]
  onChange: (value: T) => void
  size?: 'sm' | 'md'
  block?: boolean
  className?: string
  ariaLabel?: string
}

/**
 * 分段控件（shadcn 风格的本地组件，对应 magpie 顶栏/设置里的胶囊切换）：
 * 选中块是一枚会滑动、宽度随文字变化的滑块。
 */
export function Segmented<T extends string>({
  value,
  options,
  onChange,
  size = 'md',
  block = false,
  className,
  ariaLabel,
}: SegmentedProps<T>) {
  const rootRef = React.useRef<HTMLDivElement>(null)
  const [picked, setPicked] = React.useState<T | null>(null)
  const shown = picked !== null && options.some((o) => o.value === picked) ? picked : value
  const activeIndex = Math.max(0, options.findIndex((o) => o.value === shown))
  const [thumb, setThumb] = React.useState({ x: 0, w: 0 })

  React.useEffect(() => {
    if (picked === null) return
    const timer = window.setTimeout(() => setPicked((p) => (p === picked ? null : p)), 1800)
    return () => window.clearTimeout(timer)
  }, [picked])

  React.useEffect(() => {
    if (picked !== null && picked === value) setPicked(null)
  }, [picked, value])

  const measure = React.useCallback(() => {
    const root = rootRef.current
    if (!root) return
    const buttons = root.querySelectorAll<HTMLButtonElement>('[data-opt]')
    const button = buttons[Math.min(activeIndex, buttons.length - 1)]
    if (!button) return
    setThumb((prev) => {
      const next = { x: button.offsetLeft, w: button.offsetWidth }
      return prev.x === next.x && prev.w === next.w ? prev : next
    })
  }, [activeIndex])

  React.useLayoutEffect(() => {
    measure()
  }, [measure, options.length])

  React.useEffect(() => {
    const root = rootRef.current
    if (!root) return
    const observer = new ResizeObserver(measure)
    observer.observe(root)
    return () => observer.disconnect()
  }, [measure])

  const height = size === 'sm' ? 'h-[22px]' : 'h-6'
  const pad = size === 'sm' ? 'px-2' : 'px-2.5'

  return (
    <div
      ref={rootRef}
      role="tablist"
      aria-label={ariaLabel}
      className={cn('relative inline-flex max-w-full shrink-0 items-center rounded-lg bg-seg p-0.5 select-none', block && 'flex w-full', className)}
    >
      <span
        aria-hidden="true"
        className="seg-thumb pointer-events-none absolute bottom-0.5 left-0 top-0.5 rounded-md bg-seg-thumb shadow-seg"
        style={{ transform: `translateX(${thumb.x}px)`, width: thumb.w }}
      />
      {options.map((option) => {
        const on = option.value === shown
        return (
          <button
            key={option.value}
            type="button"
            role="tab"
            aria-selected={on}
            title={option.title}
            data-opt=""
            data-on={on}
            onClick={() => {
              if (option.value === value) return
              setPicked(option.value)
              onChange(option.value)
            }}
            className={cn(
              'relative z-[1] rounded-md whitespace-nowrap transition-colors duration-150 outline-none',
              height,
              pad,
              size === 'sm' ? 'text-[11.5px]' : 'text-[12.5px]',
              block ? 'flex-1' : 'shrink-0',
              on ? 'font-medium text-foreground' : 'text-ctl hover:text-fg-2',
            )}
          >
            {option.label}
          </button>
        )
      })}
    </div>
  )
}