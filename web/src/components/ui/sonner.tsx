import { Toaster as Sonner, type ToasterProps } from 'sonner'
import { useTheme } from '@/lib/theme'

function Toaster(props: ToasterProps) {
  const { resolved } = useTheme()
  return (
    <Sonner
      theme={resolved === 'dark' ? 'dark' : 'light'}
      position="bottom-right"
      duration={4200}
      closeButton={false}
      visibleToasts={4}
      {...props}
    />
  )
}

export { Toaster }