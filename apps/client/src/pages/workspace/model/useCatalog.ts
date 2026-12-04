import type { Messages } from '../../../shared/i18n'
import type { CatalogEntry, CatalogView } from '../../../shared/platform'
import { onScopeDispose, ref } from 'vue'
import { readCatalogPage } from '../../../shared/platform'

export function useCatalog(onExpired: () => void) {
  const view = ref<CatalogView>({ kind: 'recent' })
  const items = ref<CatalogEntry[]>([])
  const cursor = ref<string | null>(null)
  const cached = ref(false)
  const loading = ref(false)
  const error = ref<keyof Messages>()
  let generation = 0

  onScopeDispose(() => { generation++ })

  async function load() {
    if (loading.value) return
    const request = generation
    loading.value = true
    error.value = undefined
    try {
      const page = await readCatalogPage(view.value, cursor.value)
      if (request !== generation) return
      items.value.push(...page.items)
      cursor.value = page.next_cursor
      cached.value = page.cached === true
    } catch (reason) {
      if (request !== generation) return
      if (reason === 'SYNC_CONFLICT' && cached.value && cursor.value) {
        show(view.value)
      } else if (reason === 'AUTH_SESSION_EXPIRED') {
        error.value = 'authExpired'
        onExpired()
      } else {
        error.value = reason === 'VALIDATION_FAILED' && view.value.kind === 'search'
          ? 'catalogInvalidQuery'
          : 'catalogUnavailable'
      }
    } finally {
      if (request === generation) loading.value = false
    }
  }

  function show(next: CatalogView) {
    generation++
    view.value = next
    items.value = []
    cursor.value = null
    cached.value = false
    loading.value = false
    void load()
  }

  return { view, items, cursor, cached, loading, error, load, show }
}
