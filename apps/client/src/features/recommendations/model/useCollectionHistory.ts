import type { ListeningCollection, ListeningCollectionView } from '../../../shared/platform/listening'
import { onScopeDispose, ref, watch } from 'vue'
import { readListeningCollections } from '../../../shared/platform/listening'

export function useCollectionHistory(
  profile: () => string,
  view: () => ListeningCollectionView,
  canRefresh: () => boolean,
) {
  const items = ref<ListeningCollection[]>([])
  const cursor = ref<string>()
  const cached = ref(false)
  const loading = ref(false)
  const failed = ref(false)
  let generation = 0

  async function load(first = false) {
    if (loading.value || (!first && !cursor.value)) return
    const token = generation
    const next = first ? undefined : cursor.value
    loading.value = true
    failed.value = false
    try {
      if (first && !items.value.length) {
        const local = await readListeningCollections(view(), undefined, true).catch(() => undefined)
        if (token !== generation) return
        if (local?.items) {
          items.value = local.items
          cursor.value = local.next_cursor
          cached.value = true
        }
      }
      const page = await readListeningCollections(view(), next)
      if (token !== generation) return
      const combined = first ? page.items : [...items.value, ...page.items]
      const unique = new Map<string, ListeningCollection>()
      for (const item of combined) {
        const key = `${item.kind}:${item.identity_key ?? item.id}`
        if (!unique.has(key)) unique.set(key, item)
      }
      items.value = Array.from(unique.values())
      cursor.value = page.next_cursor
      cached.value = Boolean(page.cached)
    } catch {
      if (token === generation) failed.value = true
    } finally {
      if (token === generation) loading.value = false
    }
  }

  watch([profile, view], () => {
    generation++
    items.value = []
    cursor.value = undefined
    cached.value = false
    loading.value = false
    failed.value = false
    void load(true)
  }, { immediate: true })
  const timer = setInterval(() => {
    if (canRefresh()) void load(true)
  }, 30_000)
  onScopeDispose(() => {
    generation++
    clearInterval(timer)
  })
  return { items, cursor, cached, loading, failed, load }
}
