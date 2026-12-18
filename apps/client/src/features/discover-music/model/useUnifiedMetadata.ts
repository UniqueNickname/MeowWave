import type { MetadataCandidate } from '../../../shared/platform'
import { onScopeDispose, ref, watch } from 'vue'
import { searchMetadata } from '../../../shared/platform'

export function useUnifiedMetadata(query: () => string | undefined, revision: () => number) {
  const items = ref<MetadataCandidate[]>([])
  const loading = ref(false)
  const failed = ref(false)
  const stale = ref(false)
  const more = ref(false)
  let offset = 0
  let generation = 0
  onScopeDispose(() => { generation++ })

  async function load(append = false) {
    const current = query()
    if (!current || (append && (!more.value || loading.value))) return
    const attempt = ++generation
    const pageOffset = append ? offset + 25 : 0
    loading.value = true
    failed.value = false
    try {
      const result = await searchMetadata(current, undefined, undefined, pageOffset)
      if (attempt !== generation) return
      const rows = result?.data?.recordings ?? []
      items.value = [...new Map([...(append ? items.value : []), ...rows].map(item => [item.id, item])).values()]
      offset = pageOffset
      stale.value = result?.stale === true
      more.value = pageOffset < 500 && rows.length === 25 && (result?.data?.count ?? 0) > pageOffset + 25
    } catch {
      if (attempt === generation) failed.value = true
    } finally {
      if (attempt === generation) loading.value = false
    }
  }

  watch([query, revision], () => {
    generation++
    items.value = []
    loading.value = false
    failed.value = false
    stale.value = false
    more.value = false
    offset = 0
    if (query()) void load()
  }, { immediate: true, flush: 'sync' })

  return { items, loading, failed, stale, more, load }
}
