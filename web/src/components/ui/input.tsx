import * as React from 'react'
import { cn } from '@/lib/utils'

function Input({ className, type, ...props }: React.ComponentProps<'input'>) {
  return (
    <input
      type={type}
      data-slot="input"
      className={cn(
        'h-[30px] w-full min-w-0 rounded-lg bg-secondary px-2.5 text-[12.5px] text-foreground transition-[background-color,box-shadow] duration-150 outline-none placeholder:text-muted-foreground/85 hover:bg-secondary-hover focus-visible:bg-card focus-visible:shadow-[inset_0_0_0_1.5px_var(--accent)] disabled:pointer-events-none disabled:opacity-50',
        className,
      )}
      {...props}
    />
  )
}

function Textarea({ className, ...props }: React.ComponentProps<'textarea'>) {
  return (
    <textarea
      data-slot="textarea"
      className={cn(
        'min-h-[78px] w-full min-w-0 resize-y rounded-lg bg-secondary px-2.5 py-2 text-[12.5px] leading-relaxed text-foreground transition-[background-color,box-shadow] duration-150 outline-none placeholder:text-muted-foreground/85 hover:bg-secondary-hover focus-visible:bg-card focus-visible:shadow-[inset_0_0_0_1.5px_var(--accent)] disabled:pointer-events-none disabled:opacity-50',
        className,
      )}
      {...props}
    />
  )
}

export { Input, Textarea }