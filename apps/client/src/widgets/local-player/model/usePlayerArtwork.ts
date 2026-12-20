import type { CatalogTrack } from '../../../shared/platform'
import { ref, watch } from 'vue'
import { artworkChoiceRevision, readArtworkOverride } from '../../../shared/platform'
import { readCatalogArtwork } from '../../../shared/platform/catalog'
import { readDiscoveryArtwork } from '../../../shared/platform/discovery'

export function usePlayerArtwork(recording: () => CatalogTrack | undefined) {
  const artwork = ref<string | null>(null)
  let generation = 0

  watch([() => recording()?.id, () => recording()?.metadata?.revision, () => recording()?.metadata?.artwork_url, () => { const id = recording()?.id; return id ? artworkChoiceRevision({ kind: 'recording', id }) : 0 }], ([id, , url]) => {
    const request = ++generation
    artwork.value = null
    if (!id) return
    void (async () => {
      if (url) {
        const manual = await readArtworkOverride({ kind: 'recording', id }, false, false).catch(() => null)
        if (manual?.artwork || manual?.locked) return manual.artwork
      }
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
