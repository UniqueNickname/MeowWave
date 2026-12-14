import type { MetadataCandidate } from '../../../shared/platform'
import { onScopeDispose, ref, watch } from 'vue'
import { searchMetadata } from '../../../shared/platform'

export function useUnifiedMetadata(query: () => { title: string; artist: boolean } | undefined, revision: () => number) {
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
      const result = await searchMetadata(current.title, current.artist ? 'artist' : undefined, undefined, pageOffset)
      if (attempt !== generation) return
      const rows = result?.data?.recordings ?? []
      const name = current.title.normalize('NFKC').trim().toLowerCase()
      const filtered = current.artist ? rows.filter(item => item['artist-credit'].some(credit =>
        [credit.name, credit.artist?.name].some(value => value?.normalize('NFKC').trim().toLowerCase() === name))) : rows
      items.value = [...new Map([...(append ? items.value : []), ...filtered].map(item => [item.id, item])).values()]
      offset = pageOffset
      stale.value = result?.stale === true
      more.value = pageOffset < 500 && rows.length === 25 && (result?.data?.count ?? 0) > pageOffset + 25
    } catch {
      if (attempt === generation) failed.value = true
    } finally {
      if (attempt === generation) loading.value = false
    }
  }

  watch([() => JSON.stringify(query()), revision], () => {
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
