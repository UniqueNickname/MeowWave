import type { CatalogEntry, CatalogView, LocalCatalogView } from '../../../shared/platform'
import { ref, watch } from 'vue'
import { readCatalogPage } from '../../../shared/platform'

async function* catalogPages(view: LocalCatalogView, current: () => boolean) {
  let cursor: string | null = null
  const seen = new Set<string>()
  do {
    const page = await readCatalogPage(view, cursor)
    if (!current()) return
    yield page.items
    cursor = page.next_cursor
    if (cursor && seen.has(cursor)) return
    if (cursor) seen.add(cursor)
  } while (cursor && current())
}

export function useDiscoveryArtistCatalog(view: () => CatalogView, revision: () => number | undefined) {
  const entries = ref<CatalogEntry[]>([])
  watch([view, revision], async ([destination], _, onCleanup) => {
    entries.value = []
    if (destination.kind !== 'discovery' || destination.scope !== 'artist') return
    let current = true
    const isCurrent = () => current
    onCleanup(() => { current = false })
    try {
      const search = { kind: 'search', query: destination.title, filter: 'artist' } as const
      for await (const results of catalogPages(search, isCurrent)) {
        const match = results.find(entry => entry.kind === 'artist' && entry.artist.discovery_id === destination.id)
        if (match?.kind !== 'artist') continue
        const releases: CatalogEntry[] = []
        for await (const page of catalogPages({ kind: 'artist', id: match.artist.id, title: match.artist.name }, isCurrent)) {
          releases.push(...page.filter(entry => entry.kind === 'release'))
        }
        if (current) entries.value = releases
        return
      }
    } catch {
      // Discovery remains usable if the catalog is unavailable.
    }
  }, { immediate: true })
  return entries
}
