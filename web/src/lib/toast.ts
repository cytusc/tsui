import { toast } from 'sonner'

export type NoticeType = 'default' | 'success' | 'error' | 'warning'

/** 全局提示：Sonner 负责渲染与排队，样式在 index.css 里对齐 magpie 的卡片语言。 */
export function notify(title: string, description?: string, type: NoticeType = 'default', duration?: number) {
  const options = { description, duration }
  switch (type) {
    case 'success':
      toast.success(title, options)
      break
    case 'error':
      toast.error(title, options)
      break
    case 'warning':
      toast.warning(title, options)
      break
    default:
      toast(title, options)
  }
}