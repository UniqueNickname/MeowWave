import type { CatalogEntry, CatalogView, LocalCatalogView } from '../../../shared/platform'
import { ref, watch } from 'vue'
import { collectionReads, enforceCollectionSize, walkPages } from '../../../shared/collections'
import { readCatalogPage } from '../../../shared/platform'

function catalogPages(view: LocalCatalogView, signal: AbortSignal, visit: (entries: CatalogEntry[]) => boolean) {
  return walkPages<string | null>(null, async (cursor, pageSignal) => {
    const page = await collectionReads.read(native => readCatalogPage(view, cursor, false, native), { signal: pageSignal })
    return visit(page.items) ? page.next_cursor : null
  }, { signal })
}

export function useDiscoveryArtistCatalog(view: () => CatalogView, revision: () => number | undefined) {
  const entries = ref<CatalogEntry[]>([])
  const loading = ref(false)
  watch([view, revision], async ([destination], _, onCleanup) => {
    entries.value = []
    loading.value = destination.kind === 'discovery' && destination.scope === 'artist'
    if (destination.kind !== 'discovery' || destination.scope !== 'artist') return
    const control = new AbortController()
    onCleanup(() => control.abort())
    try {
      const search = { kind: 'search', query: destination.title, filter: 'artist' } as const
      let matched: { id: string; title: string } | undefined
      await catalogPages(search, control.signal, (results) => {
        const match = results.find(entry => entry.kind === 'artist' && entry.artist.discovery_id === destination.id)
        if (match?.kind !== 'artist') return true
        matched = { id: match.artist.id, title: match.artist.name }
        return false
      })
      if (!matched || control.signal.aborted) return
      const releases: CatalogEntry[] = []
      await catalogPages({ kind: 'artist', id: matched.id, title: matched.title }, control.signal, (page) => {
        const additions = page.filter(entry => entry.kind === 'release')
        enforceCollectionSize(releases.length + additions.length)
        releases.push(...additions)
        return true
      })
      if (!control.signal.aborted) entries.value = releases
    } catch {
      // Discovery remains usable if the catalog is unavailable.
    } finally {
      if (!control.signal.aborted) loading.value = false
    }
  }, { immediate: true })
  return { entries, loading }
}
