import * as React from 'react'
import * as SwitchPrimitive from '@radix-ui/react-switch'
import { cn } from '@/lib/utils'

function Switch({ className, ...props }: React.ComponentProps<typeof SwitchPrimitive.Root>) {
  return (
    <SwitchPrimitive.Root
      data-slot="switch"
      className={cn(
        'group peer inline-flex h-[22px] w-9 shrink-0 items-center rounded-full bg-secondary shadow-[inset_0_0_0_1px_var(--line)] transition-[background-color,box-shadow] duration-200 outline-none hover:bg-secondary-hover focus-visible:ring-2 focus-visible:ring-ring/50 disabled:cursor-not-allowed disabled:opacity-45 data-[state=checked]:bg-foreground data-[state=checked]:shadow-none',
        className,
      )}
      {...props}
    >
      <SwitchPrimitive.Thumb
        data-slot="switch-thumb"
        className="pointer-events-none block size-[18px] translate-x-0.5 rounded-full bg-muted-foreground shadow-sm transition-[transform,background-color] duration-200 ease-[cubic-bezier(.22,1,.36,1)] group-data-[state=checked]:translate-x-4 group-data-[state=checked]:bg-card"
      />
    </SwitchPrimitive.Root>
  )
}

export { Switch }