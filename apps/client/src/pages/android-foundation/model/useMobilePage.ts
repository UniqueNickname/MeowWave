import type { AndroidBrowsePage } from '../../../shared/platform'
import { nextTick, onMounted, onUnmounted, ref, shallowRef, watch } from 'vue'

/** Generation-scoped incremental read. A stale response never mutates a new
 * navigation/search; the complete playback source stays in native code. */
export function useMobilePage<T>(fetch: (cursor: string | null) => Promise<AndroidBrowsePage<T>>, key: (row: T) => string) {
  const rows = shallowRef<T[]>([])
  const next = ref<string | null>(null)
  const busy = ref(false)
  const error = ref(false)
  const sentinel = ref<HTMLElement>()
  let generation = 0
  let observer: IntersectionObserver | undefined
  function reset() { generation++; rows.value = []; next.value = null; busy.value = false; error.value = false }
  async function load(first = false) {
    if (!first && (busy.value || next.value === null)) return
    if (first) reset()
    const token = ++generation
    const cursor = next.value
    busy.value = true
    error.value = false
    try {
      const page = await fetch(cursor)
      if (token !== generation) return
      const seen = new Set(rows.value.map(key))
      const add = page.items.filter(row => {
        const id = key(row)
        if (!id || seen.has(id)) return false
        seen.add(id)
        return true
      })
      rows.value = [...rows.value, ...add]
      next.value = page.next_cursor && page.next_cursor !== cursor ? page.next_cursor : null
    } catch { if (token === generation) error.value = true }
    finally {
      if (token === generation) {
        busy.value = false
        if (!error.value && next.value !== null) {
          void nextTick(() => {
            const box = sentinel.value?.getBoundingClientRect()
            if (token === generation && box && box.top < window.innerHeight + 120 && box.bottom >= 0) void load()
          })
        }
      }
    }
  }
  onMounted(() => {
    observer = new IntersectionObserver(records => { if (records.some(row => row.isIntersecting)) void load() }, { rootMargin: '120px' })
    if (sentinel.value) observer.observe(sentinel.value)
  })
  watch(sentinel, (current, previous) => {
    if (previous) observer?.unobserve(previous)
    if (current) observer?.observe(current)
  })
  onUnmounted(() => { observer?.disconnect(); generation++ })
  return { rows, next, busy, error, sentinel, load, reset }
}
