import type { DiscoveryResult } from '../../../shared/platform'
import { computed, onScopeDispose, ref, watch } from 'vue'
import { isNativeApp } from '../../../shared/platform'
import { readDiscoveryArtwork } from '../../../shared/platform/discovery'

export function useDiscoveryArtwork(result: () => DiscoveryResult, hero: () => string | null | undefined = () => undefined) {
  const images = ref<Record<string, string | null>>({})
  const pending = new Map<string, Promise<string | null>>()
  const native = isNativeApp()
  const urls = computed(() => [...new Set([
    hero(), ...result().artists.map(artist => artist.artwork),
    ...result().albums.map(album => album.artwork),
    ...result().tracks.map(track => track.album?.artwork),
  ].filter((url): url is string => Boolean(url && !url.startsWith('data:image/'))))])
  let generation = 0
  onScopeDispose(() => { generation++ })

  watch(() => JSON.stringify(urls.value), async () => {
    if (!native) return
    const current = ++generation
    const requested = urls.value
    images.value = Object.fromEntries(requested.flatMap(url => Object.hasOwn(images.value, url) ? [[url, images.value[url]]] : []))
    const queue = requested.filter(url => !Object.hasOwn(images.value, url))
    async function worker() {
      while (queue.length) {
        if (current !== generation) return
        const url = queue.shift()!
        while (!pending.has(url) && pending.size >= 4) {
          await Promise.race(pending.values())
          if (current !== generation) return
        }
        let read = pending.get(url)
        if (!read) {
          read = readDiscoveryArtwork(url)
            .then(value => typeof value === 'string' && value.startsWith('data:image/') ? value : null)
            .catch(() => null)
            .finally(() => { pending.delete(url) })
          pending.set(url, read)
        }
        const image = await read
        if (current === generation) images.value[url] = image
      }
    }
    await Promise.all(Array.from({ length: Math.min(4, queue.length) }, worker))
  }, { immediate: true })

  function artwork(url?: string | null) {
    return url ? images.value[url] ?? url : undefined
  }

  function settledArtwork(url?: string | null) {
    if (!url) return undefined
    if (!native || url.startsWith('data:image/')) return url
    const resolved = images.value[url]
    if (resolved !== undefined) return resolved ?? url
  }

  return { artwork, settledArtwork }
}
