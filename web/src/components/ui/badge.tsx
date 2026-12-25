import * as React from 'react'
import { cva, type VariantProps } from 'class-variance-authority'
import { cn } from '@/lib/utils'

const badgeVariants = cva(
  'inline-flex h-[18px] shrink-0 items-center rounded-[4px] px-1.5 text-[9.5px] font-semibold uppercase tracking-[.04em] whitespace-nowrap',
  {
    variants: {
      variant: {
        muted: 'bg-secondary text-muted-foreground',
        green: 'bg-green-soft text-green',
        accent: 'bg-primary-soft text-primary',
        red: 'bg-destructive-soft text-destructive',
        amber: 'bg-amber-soft text-amber',
      },
      plain: {
        true: 'font-medium normal-case tracking-normal',
        false: '',
      },
    },
    defaultVariants: { variant: 'muted', plain: false },
  },
)

function Badge({ className, variant, plain, ...props }: React.ComponentProps<'span'> & VariantProps<typeof badgeVariants>) {
  return <span data-slot="badge" className={cn(badgeVariants({ variant, plain }), className)} {...props} />
}

export { Badge, badgeVariants }