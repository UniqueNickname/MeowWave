import type { CatalogTrack } from '../../../shared/platform'
import { ref, watch } from 'vue'
import { readCatalogArtwork } from '../../../shared/platform/catalog'
import { readDiscoveryArtwork } from '../../../shared/platform/discovery'

export function usePlayerArtwork(recording: () => CatalogTrack | undefined) {
  const artwork = ref<string | null>(null)
  let generation = 0

  watch(() => recording()?.id, (id) => {
    const request = ++generation
    artwork.value = null
    if (!id) return
    void readCatalogArtwork('recording', id).then((value) => {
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
