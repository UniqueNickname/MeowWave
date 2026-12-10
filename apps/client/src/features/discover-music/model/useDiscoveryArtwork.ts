import type { DiscoveryResult } from '../../../shared/platform'
import { onScopeDispose, ref, watch } from 'vue'
import { readDiscoveryArtwork } from '../../../shared/platform/discovery'

export function useDiscoveryArtwork(result: () => DiscoveryResult) {
  const images = ref<Record<string, string>>({})
  let generation = 0
  onScopeDispose(() => { generation++ })

  watch(result, async (page) => {
    const current = ++generation
    const urls = [...new Set([
      ...page.artists.map(artist => artist.artwork),
      ...page.albums.map(album => album.artwork),
      ...page.tracks.map(track => track.album?.artwork),
    ].filter((url): url is string => Boolean(url)))]
    images.value = Object.fromEntries(urls.flatMap(url => images.value[url] ? [[url, images.value[url]]] : []))
    const pending = urls.filter(url => !images.value[url])
    async function worker() {
      while (pending.length) {
        if (current !== generation) return
        const url = pending.shift()!
        const image = await readDiscoveryArtwork(url).catch(() => null)
        if (current === generation && typeof image === 'string' && image.startsWith('data:image/')) {
          images.value[url] = image
        }
      }
    }
    await Promise.all(Array.from({ length: Math.min(4, pending.length) }, worker))
  }, { immediate: true })

  function artwork(url?: string | null) {
    return url ? images.value[url] ?? url : undefined
  }

  return { artwork }
}
