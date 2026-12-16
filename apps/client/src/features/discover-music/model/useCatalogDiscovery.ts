import type { DiscoveryRequest, DiscoveryResult } from '../../../shared/platform'
import { onScopeDispose, ref, watch } from 'vue'
import { createRequestScope, readLocalSnapshot, rememberBounded, sameSnapshot, walkPages } from '../../../shared/collections'
import { discoverCatalog, isSessionInvalidated } from '../../../shared/platform'

function mergeById<T extends { id: string }>(previous: T[], next: T[]) {
  return [...new Map([...previous, ...next].map(item => [item.id, item])).values()]
}

export function mergeDiscoveryPages(previous: DiscoveryResult, next: DiscoveryResult): DiscoveryResult {
  return {
    artists: mergeById(previous.artists, next.artists),
    albums: mergeById(previous.albums, next.albums),
    tracks: mergeById(previous.tracks, next.tracks),
    next_offset: next.next_offset,
    partial: previous.partial || next.partial,
  }
}

export function useCatalogDiscovery(request: () => DiscoveryRequest | undefined, revision: () => number, snapshots?: () => Map<string, DiscoveryResult>) {
  const result = ref<DiscoveryResult>()
  const loading = ref(false)
  const checkingLocal = ref(false)
  const failed = ref(false)
  const scope = createRequestScope()

  onScopeDispose(() => { scope.invalidate() })

  async function readPages(current: DiscoveryRequest, offset: number, attempt: number, base?: DiscoveryResult, localOnly = false) {
    let combined = base
    await walkPages(offset, async (next) => {
      const page = await discoverCatalog({ ...current, offset: next }, localOnly)
      if (!page || !Array.isArray(page.tracks) || !Array.isArray(page.artists) || !Array.isArray(page.albums)) throw new Error('Invalid catalog response')
      if (page.next_offset === next) throw new Error('Repeated discovery offset')
      if (localOnly && page.partial) throw new Error('Incomplete local discovery page')
      combined = combined ? mergeDiscoveryPages(combined, page) : page
      return current.scope === 'release' ? page.next_offset ?? null : null
    }, { active: () => scope.active(attempt), repeatedMessage: 'Repeated discovery offset' })
    return combined
  }

  function remember(cache: Map<string, DiscoveryResult> | undefined, key: string, value: DiscoveryResult) {
    if (!cache || value.partial || value.next_offset != null || !value.tracks.length) return
    rememberBounded(cache, key, value)
  }

  async function load(more = false) {
    const current = request()
    if (!current) return
    const offset = more ? result.value?.next_offset : 0
    if (offset == null || (more && loading.value)) return
    const attempt = scope.invalidate()
    const release = current.scope === 'release' && !more
    const cache = snapshots?.()
    const key = JSON.stringify(current)
    const saved = release ? cache?.get(key) : undefined
    if (saved && !result.value) result.value = saved
    loading.value = !release || !result.value
    failed.value = false
    try {
      if (release && !result.value) {
        checkingLocal.value = true
        const local = await readLocalSnapshot(() => readPages(current, offset, attempt, undefined, true), () => scope.active(attempt))
        if (!scope.active(attempt)) return
        checkingLocal.value = false
        if (local?.tracks.length && !local.partial) {
          result.value = local
          remember(cache, key, local)
          loading.value = false
        }
      }
      if (release && result.value && !navigator.onLine) return
      const updated = await readPages(current, offset, attempt, more ? result.value : undefined)
      if (!scope.active(attempt) || !updated) return
      if (release && result.value && updated.partial) return
      if (!sameSnapshot(result.value, updated)) result.value = updated
      if (release) remember(cache, key, updated)
    } catch (reason) {
      if (!scope.active(attempt)) return
      if (isSessionInvalidated(reason)) {
        cache?.clear()
        result.value = undefined
      }
      if (!release || !result.value) failed.value = true
    } finally {
      if (scope.active(attempt)) {
        loading.value = false
        checkingLocal.value = false
      }
    }
  }

  watch([() => JSON.stringify(request()), revision, () => snapshots?.()], (next, previous) => {
    scope.invalidate()
    if (next[0] !== previous?.[0] || next[2] !== previous?.[2]) result.value = undefined
    failed.value = false
    loading.value = false
    checkingLocal.value = false
    if (request()) void load()
  }, { immediate: true, flush: 'sync' })

  return { result, loading, checkingLocal, failed, load }
}
