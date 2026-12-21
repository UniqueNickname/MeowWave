import type { CatalogView, DiscoveryResult } from '../../../shared/platform'
import { watch } from 'vue'
import { useRoute, useRouter } from 'vue-router'
import { catalogLocation } from './workspaceRouter'

export function useCanonicalArtistRoute(view: () => CatalogView, result: () => DiscoveryResult | undefined) {
  const route = useRoute()
  const router = useRouter()
  watch([view, result], ([page, found]) => {
    if (page.kind !== 'artist' && (page.kind !== 'discovery' || page.scope !== 'artist')) return
    const canonical = found?.canonical_artists?.[page.id]
    if (!canonical || page.id === canonical || route?.params.id !== page.id) return
    const title = found?.artists.find(artist => artist.id === canonical)?.name ?? page.title
    if (route.query.artistDownloads === '1') {
      void router.replace({ name: 'artist', params: { id: canonical }, query: { title, artistDownloads: '1' } })
    } else {
      void router.replace(catalogLocation({ kind: 'artist', id: canonical, title }))
    }
  })
}
