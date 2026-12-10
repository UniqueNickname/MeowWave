import type { DiscoveryRequest, DiscoveryResult } from '../../../shared/platform'
import { onScopeDispose, ref, watch } from 'vue'
import { discoverCatalog } from '../../../shared/platform'

export function useCatalogDiscovery(request: () => DiscoveryRequest | undefined, revision: () => number) {
  const result = ref<DiscoveryResult>()
  const loading = ref(false)
  const failed = ref(false)
  let generation = 0

  onScopeDispose(() => { generation++ })

  async function load(more = false) {
    const current = request()
    if (!current) return
    const offset = more ? result.value?.next_offset : 0
    if (offset == null || (more && loading.value)) return
    const attempt = ++generation
    loading.value = true
    failed.value = false
    try {
      const page = await discoverCatalog({ ...current, offset })
      if (attempt !== generation) return
      if (!page || !Array.isArray(page.tracks) || !Array.isArray(page.artists) || !Array.isArray(page.albums)) throw new Error('Invalid catalog response')
      result.value = more && result.value
        ? { ...result.value, tracks: [...new Map([...result.value.tracks, ...page.tracks].map(track => [track.id, track])).values()], next_offset: page.next_offset, partial: result.value.partial || page.partial }
        : page
    } catch {
      if (attempt === generation) failed.value = true
    } finally {
      if (attempt === generation) loading.value = false
    }
  }

  watch([() => JSON.stringify(request()), revision], () => {
    generation++
    result.value = undefined
    failed.value = false
    loading.value = false
    if (request()) void load()
  }, { immediate: true, flush: 'sync' })

  return { result, loading, failed, load }
}
