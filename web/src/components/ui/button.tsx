import * as React from 'react'
import { Slot } from '@radix-ui/react-slot'
import { cva, type VariantProps } from 'class-variance-authority'
import { cn } from '@/lib/utils'

const buttonVariants = cva(
  'inline-flex shrink-0 items-center justify-center gap-1.5 whitespace-nowrap rounded-md text-[12.5px] font-medium transition-[background-color,color,filter,transform,opacity] duration-150 outline-none focus-visible:ring-2 focus-visible:ring-ring/50 active:scale-[.97] disabled:pointer-events-none disabled:opacity-50 [&_svg]:pointer-events-none [&_svg]:shrink-0',
  {
    variants: {
      variant: {
        default: 'bg-primary text-primary-foreground hover:brightness-105',
        secondary: 'bg-secondary text-secondary-foreground hover:bg-secondary-hover',
        ghost: 'text-ctl hover:bg-secondary hover:text-foreground',
        outline: 'rounded-full bg-card text-foreground shadow-[inset_0_0_0_1px_var(--line)] hover:bg-secondary',
        destructive: 'bg-destructive-soft text-destructive hover:bg-destructive hover:text-white',
        link: 'text-primary underline-offset-4 hover:underline',
      },
      size: {
        default: 'h-7 px-2.5',
        sm: 'h-6 gap-1 rounded-[7px] px-2 text-[11.5px]',
        icon: 'size-7',
        'icon-sm': 'size-6 rounded-[7px]',
      },
    },
    defaultVariants: { variant: 'secondary', size: 'default' },
  },
)

function Button({
  className,
  variant,
  size,
  asChild = false,
  ...props
}: React.ComponentProps<'button'> & VariantProps<typeof buttonVariants> & { asChild?: boolean }) {
  const Comp = asChild ? Slot : 'button'
  return <Comp data-slot="button" className={cn(buttonVariants({ variant, size, className }))} {...props} />
}

export { Button, buttonVariants }