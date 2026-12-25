import { cn } from '@/lib/utils'

function Skeleton({ className, ...props }: React.ComponentProps<'div'>) {
  return <div data-slot="skeleton" className={cn('skeleton h-3 rounded-[5px]', className)} {...props} />
}

export { Skeleton }