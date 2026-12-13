import type { DiscoveryRequest, DiscoveryResult } from '../../../shared/platform'
import { onScopeDispose, ref, watch } from 'vue'
import { discoverCatalog } from '../../../shared/platform'

export function useCatalogDiscovery(request: () => DiscoveryRequest | undefined, revision: () => number) {
  const result = ref<DiscoveryResult>()
  const loading = ref(false)
  const failed = ref(false)
  let generation = 0

  function reconnect() {
    if (failed.value && !loading.value && request()) void load()
  }

  window.addEventListener('online', reconnect)
  onScopeDispose(() => {
    generation++
    window.removeEventListener('online', reconnect)
  })

  async function load(more = false) {
    const current = request()
    if (!current) return
    const offset = more ? result.value?.next_offset : 0
    if (offset == null || (more && loading.value)) return
    const attempt = ++generation
    loading.value = true
    failed.value = false
    try {
      let next: number | null | undefined = offset
      let combined = more ? result.value : undefined
      const seen = new Set<number>()
      do {
        if (next == null || seen.has(next)) throw new Error('Repeated discovery offset')
        seen.add(next)
        const page = await discoverCatalog({ ...current, offset: next })
        if (attempt !== generation) return
        if (!page || !Array.isArray(page.tracks) || !Array.isArray(page.artists) || !Array.isArray(page.albums)) throw new Error('Invalid catalog response')
        combined = combined
          ? { ...combined, tracks: [...new Map([...combined.tracks, ...page.tracks].map(track => [track.id, track])).values()], next_offset: page.next_offset, partial: combined.partial || page.partial }
          : page
        next = page.next_offset
      } while (current.scope === 'release' && next != null)
      result.value = combined
    } catch {
      if (attempt === generation) failed.value = true
    } finally {
      if (attempt === generation) loading.value = false
    }
  }

  watch([() => JSON.stringify(request()), revision], ([key], previous) => {
    generation++
    if (key !== previous?.[0]) result.value = undefined
    failed.value = false
    loading.value = false
    if (request()) void load()
  }, { immediate: true, flush: 'sync' })

  return { result, loading, failed, load }
}
