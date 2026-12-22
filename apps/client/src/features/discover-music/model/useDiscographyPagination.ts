import type { Ref } from 'vue'
import { computed, onScopeDispose, ref, watch } from 'vue'
import { discographyColumns, discographyPageCount } from './discographyView'

export function useDiscographyPagination(root: Ref<HTMLElement | undefined>, count: () => number) {
  const columns = ref(9)
  const page = ref(1)
  const size = computed(() => columns.value * 2)
  const totalPages = computed(() => discographyPageCount(count(), size.value))
  const start = computed(() => (page.value - 1) * size.value)
  let observer: ResizeObserver | undefined
  let frame: number | undefined

  function measure() {
    const element = root.value
    if (!element || !element.clientWidth) return
    // Read actual CSS lengths via the root text size; the same tokens are used by the grid.
    const style = getComputedStyle(element)
    const rootFontSize = Number.parseFloat(getComputedStyle(document.documentElement).fontSize) || 16
    const pixels = (value: string, fallback: number) => {
      const amount = Number.parseFloat(value)
      return Number.isFinite(amount) ? amount * (value.trim().endsWith('rem') ? rootFontSize : 1) : fallback
    }
    const minimum = pixels(style.getPropertyValue('--media-card-width'), 150)
    const gap = pixels(style.getPropertyValue('--media-card-gap'), 18)
    const next = discographyColumns(element.clientWidth, minimum, gap)
    if (next === columns.value) return
    const previousStart = start.value
    columns.value = next
    const nextPage = Math.floor(previousStart / size.value) + 1
    page.value = count() ? Math.min(totalPages.value, nextPage) : nextPage
  }

  function scheduleMeasure() {
    if (frame !== undefined) return
    frame = requestAnimationFrame(() => {
      frame = undefined
      measure()
    })
  }
  function disconnect() {
    observer?.disconnect()
    if (frame !== undefined) cancelAnimationFrame(frame)
    frame = undefined
  }
  watch(root, (element) => {
    disconnect()
    if (!element) return
    measure()
    if (typeof ResizeObserver !== 'undefined') {
      observer = new ResizeObserver(scheduleMeasure)
      observer.observe(element)
    }
  }, { flush: 'post' })
  // The parent may briefly show a skeleton while its cached data refreshes.
  // Keep the page until the next nonempty snapshot; explicit filter/artist changes reset it.
  watch([totalPages, count], ([total, items]) => { if (items) page.value = Math.min(total, page.value) })
  onScopeDispose(disconnect)
  return { columns, page, size, totalPages, start }
}
