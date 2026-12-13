import type { DiscoveryRequest, DiscoveryResult } from '../../../shared/platform'
import { onScopeDispose, ref, watch } from 'vue'
import { discoverCatalog } from '../../../shared/platform'

export function useCatalogDiscovery(request: () => DiscoveryRequest | undefined, revision: () => number) {
  const result = ref<DiscoveryResult>()
  const loading = ref(false)
  const failed = ref(false)
  let generation = 0
  let timer: ReturnType<typeof setTimeout> | undefined
  let failures = 0
  let retryable = false
  let rateLimited = false
  let retryMore = false

  function cancelRetry() {
    clearTimeout(timer)
    timer = undefined
  }

  function reconnect() {
    if (retryable && !rateLimited && failed.value && !loading.value && request()) void load(retryMore)
  }

  function scheduleRetry(reason: unknown, more: boolean) {
    rateLimited = reason === 'RATE_LIMIT_EXCEEDED'
    retryable = rateLimited || reason === 'SERVER_UNREACHABLE' || reason === 'SERVICE_UNAVAILABLE'
    retryMore = more
    if (!retryable) return
    const delay = Math.min(300000, (rateLimited ? 60000 : 30000) * 2 ** failures)
    failures = Math.min(failures + 1, 4)
    timer = setTimeout(() => {
      timer = undefined
      if (navigator.onLine && request()) void load(more)
      else rateLimited = false
    }, delay)
  }

  window.addEventListener('online', reconnect)
  onScopeDispose(() => {
    generation++
    cancelRetry()
    window.removeEventListener('online', reconnect)
  })

  async function load(more = false) {
    const current = request()
    if (!current) return
    const offset = more ? result.value?.next_offset : 0
    if (offset == null || (more && loading.value)) return
    cancelRetry()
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
      failures = 0
      retryable = false
      rateLimited = false
    } catch (reason) {
      if (attempt === generation) {
        failed.value = true
        scheduleRetry(reason, more)
      }
    } finally {
      if (attempt === generation) loading.value = false
    }
  }

  watch([() => JSON.stringify(request()), revision], ([key], previous) => {
    generation++
    cancelRetry()
    failures = 0
    retryable = false
    rateLimited = false
    if (key !== previous?.[0]) result.value = undefined
    failed.value = false
    loading.value = false
    if (request()) void load()
  }, { immediate: true, flush: 'sync' })

  return { result, loading, failed, load }
}
