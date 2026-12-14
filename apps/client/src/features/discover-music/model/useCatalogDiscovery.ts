import type { DiscoveryRequest, DiscoveryResult } from '../../../shared/platform'
import { onScopeDispose, ref, watch } from 'vue'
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
  let generation = 0

  onScopeDispose(() => { generation++ })

  async function readPages(current: DiscoveryRequest, offset: number, attempt: number, base?: DiscoveryResult, localOnly = false) {
    let next: number | null | undefined = offset
    let combined = base
    const seen = new Set<number>()
    do {
      if (next == null || seen.has(next)) throw new Error('Repeated discovery offset')
      seen.add(next)
      const page = await discoverCatalog({ ...current, offset: next }, localOnly)
      if (attempt !== generation) return undefined
      if (!page || !Array.isArray(page.tracks) || !Array.isArray(page.artists) || !Array.isArray(page.albums)) throw new Error('Invalid catalog response')
      if (localOnly && page.partial) throw new Error('Incomplete local discovery page')
      combined = combined ? mergeDiscoveryPages(combined, page) : page
      next = page.next_offset
    } while (current.scope === 'release' && next != null)
    return combined
  }

  function remember(cache: Map<string, DiscoveryResult> | undefined, key: string, value: DiscoveryResult) {
    if (!cache || value.partial || !value.tracks.length) return
    cache.delete(key)
    cache.set(key, value)
    while (cache.size > 12) cache.delete(cache.keys().next().value!)
  }

  async function load(more = false) {
    const current = request()
    if (!current) return
    const offset = more ? result.value?.next_offset : 0
    if (offset == null || (more && loading.value)) return
    const attempt = ++generation
    const release = current.scope === 'release' && !more
    const cache = snapshots?.()
    const key = JSON.stringify(current)
    const saved = release ? cache?.get(key) : undefined
    if (saved) result.value = saved
    loading.value = !release || !result.value
    failed.value = false
    try {
      if (release && !result.value) {
        checkingLocal.value = true
        const local = await readPages(current, offset, attempt, undefined, true).catch(() => undefined)
        if (attempt !== generation) return
        checkingLocal.value = false
        if (local?.tracks.length && !local.partial) {
          result.value = local
          remember(cache, key, local)
          loading.value = false
        }
      }
      const updated = await readPages(current, offset, attempt, more ? result.value : undefined)
      if (attempt !== generation || !updated) return
      if (release && result.value && updated.partial) return
      if (JSON.stringify(result.value) !== JSON.stringify(updated)) result.value = updated
      if (release) remember(cache, key, updated)
    } catch (reason) {
      if (attempt !== generation) return
      if (isSessionInvalidated(reason)) {
        cache?.delete(key)
        result.value = undefined
      }
      if (!release || !result.value) failed.value = true
    } finally {
      if (attempt === generation) {
        loading.value = false
        checkingLocal.value = false
      }
    }
  }

  watch([() => JSON.stringify(request()), revision, () => snapshots?.()], () => {
    generation++
    result.value = undefined
    failed.value = false
    loading.value = false
    checkingLocal.value = false
    if (request()) void load()
  }, { immediate: true, flush: 'sync' })

  return { result, loading, checkingLocal, failed, load }
}
