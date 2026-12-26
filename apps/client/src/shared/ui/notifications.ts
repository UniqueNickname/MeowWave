import { toast } from 'vue-sonner'

export const notify = {
  loading(message: string) {
    const id = toast.loading(message)
    return () => toast.dismiss(id)
  },
  success(message: string) {
    toast.success(message, { duration: 3500 })
  },
  error(message: string) {
    toast.error(message, { duration: 6500 })
  },
}
