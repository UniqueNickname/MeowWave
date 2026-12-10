import { toast } from 'vue-sonner'

export const notify = {
  success(message: string) {
    toast.success(message, { duration: 3500 })
  },
  error(message: string) {
    toast.error(message, { duration: 6500 })
  },
}
