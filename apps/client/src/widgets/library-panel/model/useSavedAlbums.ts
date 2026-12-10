import type { CatalogEntry } from '../../../shared/platform'
import { computed, onScopeDispose, ref, watch } from 'vue'
import { readCatalogPage } from '../../../shared/platform'

type AlbumEntry = Extract<CatalogEntry, { kind: 'release' }>

export function useSavedAlbums(active: () => boolean, revision: () => number) {
  const items = ref<AlbumEntry[]>([])
  const cursor = ref<string | null>(null)
  const loading = ref(false)
  const failed = ref(false)
  let generation = 0

  onScopeDispose(() => { generation++ })

  async function load(reset = false) {
    if (!active() || (!reset && (loading.value || !cursor.value))) return
    const request = ++generation
    loading.value = true
    failed.value = false
    try {
      const page = await readCatalogPage({ kind: 'saved_albums' }, reset ? null : cursor.value)
      if (request !== generation) return
      const next = page.items.filter((item): item is AlbumEntry => item.kind === 'release')
      items.value = [...new Map([...(reset ? [] : items.value), ...next].map(item => [item.release.id, item])).values()]
      cursor.value = page.next_cursor
    } catch (reason) {
      if (request !== generation) return
      if (!reset && reason === 'SYNC_CONFLICT') {
        void load(true)
        return
      }
      failed.value = true
    } finally {
      if (request === generation) loading.value = false
    }
  }

  watch([active, revision], ([enabled]) => {
    if (enabled) void load(true)
    else {
      generation++
      items.value = []
      cursor.value = null
      loading.value = false
      failed.value = false
    }
  }, { immediate: true })

  return { items, loading, failed, hasMore: computed(() => Boolean(cursor.value)), load }
}
