import type { ComputedRef, Ref } from 'vue'
import { computed, onScopeDispose, ref, watch } from 'vue'

/** Accessible viewport-sized pages keep mounted rows and observers bounded. */
export function useDownloadPages<T>(all: ComputedRef<T[]>, page: Ref<number>) {
  const sizeForViewport = () => Math.max(12, Math.min(36, Math.ceil(window.innerHeight / 64) + 4))
  const size = ref(sizeForViewport())
  const count = computed(() => Math.max(1, Math.ceil(all.value.length / size.value)))
  const rows = computed(() => all.value.slice(page.value * size.value, (page.value + 1) * size.value))
  watch(count, pages => { page.value = Math.min(page.value, pages - 1) }, { flush: 'sync' })
  function resize() {
    const anchor = page.value * size.value
    const next = sizeForViewport()
    if (next === size.value) return
    size.value = next
    page.value = Math.min(count.value - 1, Math.floor(anchor / next))
  }
  window.addEventListener('resize', resize)
  onScopeDispose(() => window.removeEventListener('resize', resize))
  return {
    rows, count, page,
    move: (direction: -1 | 1) => {
      page.value = Math.max(0, Math.min(count.value - 1, page.value + direction))
    },
  }
}
