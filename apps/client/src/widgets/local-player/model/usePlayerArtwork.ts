import type { CatalogTrack } from '../../../shared/platform'
import { ref, watch } from 'vue'
import { readCatalogArtwork } from '../../../shared/platform/catalog'
import { readDiscoveryArtwork } from '../../../shared/platform/discovery'

export function usePlayerArtwork(recording: () => CatalogTrack | undefined) {
  const artwork = ref<string | null>(null)
  let generation = 0

  watch([() => recording()?.id, () => recording()?.metadata?.revision, () => recording()?.metadata?.artwork_url], ([id, , url]) => {
    const request = ++generation
    artwork.value = null
    if (!id) return
    void (async () => {
      const image = url ? await readDiscoveryArtwork(url).catch(() => null) : null
      return image ?? await readCatalogArtwork('recording', id)
    })().then((value) => {
      if (request === generation) artwork.value = value
    }).catch(() => {})
  }, { flush: 'sync' })

  function external(cover?: string) {
    const request = ++generation
    artwork.value = cover ?? null
    if (cover?.startsWith('https://cdn-images.dzcdn.net/')) {
      void readDiscoveryArtwork(cover).then((value) => {
        if (request === generation && value) artwork.value = value
      }).catch(() => {})
    }
  }

  return { artwork, external }
}
