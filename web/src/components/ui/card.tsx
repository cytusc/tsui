import * as React from 'react'
import { cn } from '@/lib/utils'

/** magpie 的列表卡片：1px 描边、12px 圆角、内部行用细线分隔。 */
function ListCard({ className, ...props }: React.ComponentProps<'div'>) {
  return <div data-slot="list-card" className={cn('flex-none overflow-hidden rounded-xl border border-line bg-card', className)} {...props} />
}

function ListHead({ className, ...props }: React.ComponentProps<'div'>) {
  return (
    <div
      data-slot="list-head"
      className={cn('flex min-h-9 items-center gap-2 border-b border-line-2 px-3.5 py-1.5 text-xs font-semibold text-fg-2', className)}
      {...props}
    />
  )
}

function ListFoot({ className, ...props }: React.ComponentProps<'div'>) {
  return (
    <div
      data-slot="list-foot"
      className={cn('flex min-h-[34px] flex-wrap items-center gap-2 border-t border-line-2 px-3.5 py-2 text-[11.5px] text-muted-foreground', className)}
      {...props}
    />
  )
}

function SectionLabel({ className, ...props }: React.ComponentProps<'div'>) {
  return (
    <div
      data-slot="section-label"
      className={cn('mt-1.5 mb-[-4px] flex items-center gap-1.5 px-1 text-[11px] font-semibold uppercase tracking-[.045em] text-muted-foreground first:mt-0', className)}
      {...props}
    />
  )
}

function Banner({ tone = 'warn', className, ...props }: React.ComponentProps<'div'> & { tone?: 'warn' | 'error' }) {
  return (
    <div
      data-slot="banner"
      className={cn(
        'flex shrink-0 items-start gap-2 border-b border-line-2 px-3.5 py-2 text-xs leading-relaxed',
        tone === 'error' ? 'bg-destructive-soft text-destructive' : 'bg-amber-soft text-amber',
        className,
      )}
      {...props}
    />
  )
}

function Empty({ title, detail, className, children }: { title: string; detail?: string; className?: string; children?: React.ReactNode }) {
  return (
    <div className={cn('px-4 py-9 text-center text-[12.5px] text-muted-foreground', className)}>
      <b className="mb-1 block text-[13px] font-medium text-foreground">{title}</b>
      {detail && <span>{detail}</span>}
      {children}
    </div>
  )
}

export { ListCard, ListHead, ListFoot, SectionLabel, Banner, Empty }