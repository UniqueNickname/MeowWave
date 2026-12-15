import type { DiscoveryAlbum, DiscoveryTrack } from '../../../shared/platform'
import { shallowRef, watch } from 'vue'
import { discoverCatalog } from '../../../shared/platform/discovery'

export function useDiscographyEvidence(artist: () => string | undefined, candidates: () => DiscoveryAlbum[]) {
  const tracks = shallowRef<Record<string, DiscoveryTrack[]>>({})
  watch([artist, () => candidates().map(album => album.id).join(',')], async ([id, ids], previous, onCleanup) => {
    if (previous?.[0] !== id) tracks.value = {}
    if (!id || !ids) return
    let active = true
    onCleanup(() => { active = false })
    const pending = ids.split(',').filter(albumId => !(albumId in tracks.value))
    for (let offset = 0; offset < pending.length; offset += 4) {
      const pages = await Promise.allSettled(pending.slice(offset, offset + 4).map(async (albumId) => {
        const page = await discoverCatalog({ scope: 'release', id: albumId })
        return [albumId, page.partial || page.next_offset !== null ? [] : page.tracks] as const
      }))
      if (!active) return
      tracks.value = {
        ...tracks.value,
        ...Object.fromEntries(pages.flatMap(page => page.status === 'fulfilled' ? [page.value] : [])),
      }
    }
  }, { immediate: true })
  return tracks
}
