import type { CollectionCache } from '../../../shared/collections'
import type { DiscoveryRequest, DiscoveryResult } from '../../../shared/platform'
import { computed, onScopeDispose, ref, watch } from 'vue'
import { collectionReadKey, collectionReads, createRequestScope, enforceCollectionSize, isCollectionLimit, readLocalSnapshot, sameSnapshot, walkPages } from '../../../shared/collections'
import { discoverCatalog, isSessionInvalidated } from '../../../shared/platform'

function mergeById<T extends { id: string }>(previous: T[], next: T[]) {
  return [...new Map([...previous, ...next].map(item => [item.id, item])).values()]
}

export function mergeDiscoveryPages(previous: DiscoveryResult, next: DiscoveryResult): DiscoveryResult {
  const canonical = { ...previous.canonical_artists, ...next.canonical_artists }
  const releases = { ...previous.release_card_aliases, ...next.release_card_aliases }
  const manualIds = { ...previous.manual_release_merge_ids, ...next.manual_release_merge_ids }
  const manualRules = [...new Map([...previous.manual_release_merges ?? [], ...next.manual_release_merges ?? []].map(rule => [JSON.stringify(rule.release_ids.slice().sort()), rule])).values()]
  const known = new Set<string>()
  const artists = mergeById(previous.artists, next.artists).filter((artist) => {
    const id = canonical[artist.id] ?? artist.id
    if (known.has(id)) return false
    known.add(id)
    return true
  })
  return {
    ...(Object.keys(canonical).length ? { canonical_artists: canonical } : {}),
    ...(Object.keys(releases).length ? { release_card_aliases: releases } : {}),
    ...(Object.keys(manualIds).length ? { manual_release_merge_ids: manualIds } : {}),
    ...(manualRules.length ? { manual_release_merges: manualRules } : {}),
    artists,
    albums: mergeById(previous.albums, next.albums).filter(album => !Object.hasOwn(releases, album.id)),
    tracks: mergeById(previous.tracks, next.tracks),
    next_offset: next.next_offset,
    partial: previous.partial || next.partial,
  }
}

// A release recording pair is current online response evidence, not a
// cacheable presentation hint. Never resurrect it from a saved page.
export function withoutReleaseRecordingProof(value: DiscoveryResult): DiscoveryResult {
  if (!value.verified_release_recording_pairs) return value
  const { verified_release_recording_pairs: _, ...rest } = value
  return rest
}

export function useCatalogDiscovery(request: () => DiscoveryRequest | undefined, revision: () => number, snapshots?: () => CollectionCache<string, DiscoveryResult>, continueArtistPages: () => boolean = () => false) {
  const result = ref<DiscoveryResult>()
  const loading = ref(false)
  const loadingMore = ref(false)
  const checkingLocal = ref(false)
  const failed = ref(false)
  const limited = ref(false)
  const scope = createRequestScope()
  const continuousArtist = ref(false)
  const continuationBlocked = ref(false)
  const attemptedOffsets = new Set<number>()
  const artistMore = computed(() => result.value?.next_offset != null && (!continuousArtist.value || continuationBlocked.value))
  const artistMoreRetry = computed(() => continuousArtist.value && continuationBlocked.value)

  function clearReleaseProof() {
    if (result.value) result.value = withoutReleaseRecordingProof(result.value)
  }
  window.addEventListener('offline', clearReleaseProof)
  onScopeDispose(() => { scope.invalidate(); window.removeEventListener('offline', clearReleaseProof) })

  async function readPages(current: DiscoveryRequest, offset: number, attempt: number, base?: DiscoveryResult, localOnly = false) {
    let combined = base
    const owner = snapshots?.() ?? scope
    await walkPages(offset, async (next, signal) => {
      const page = await collectionReads.read(native => discoverCatalog({ ...current, offset: next }, localOnly, native), {
        signal, key: collectionReadKey(owner, 'discovery', revision(), current, next, localOnly),
      })
      if (!page || !Array.isArray(page.tracks) || !Array.isArray(page.artists) || !Array.isArray(page.albums)) throw new Error('Invalid catalog response')
      if (page.next_offset === next) throw new Error('Repeated discovery offset')
      if (localOnly && page.partial) throw new Error('Incomplete local discovery page')
      combined = combined ? mergeDiscoveryPages(combined, page) : page
      enforceCollectionSize(combined.tracks.length + combined.albums.length + combined.artists.length)
      return current.scope === 'release' ? page.next_offset ?? null : null
    }, { active: () => scope.active(attempt), signal: scope.signal(attempt), repeatedMessage: 'Repeated discovery offset' })
    return combined
  }

  function remember(cache: CollectionCache<string, DiscoveryResult> | undefined, key: string, value: DiscoveryResult) {
    if (!cache || value.partial || value.next_offset != null || !value.tracks.length) return
    cache.set(key, withoutReleaseRecordingProof(value))
  }

  async function load(more = false) {
    const current = request()
    if (!current) return
    const offset = more ? result.value?.next_offset : 0
    if (offset == null || (more && loading.value)) return
    continuousArtist.value = current.scope === 'artist' && continueArtistPages()
    if (!more || continuationBlocked.value) {
      attemptedOffsets.clear()
      continuationBlocked.value = false
    }
    if (continuousArtist.value) attemptedOffsets.add(offset)
    const attempt = scope.invalidate()
    const release = current.scope === 'release' && !more
    const cache = snapshots?.()
    const key = JSON.stringify(current)
    const saved = release ? cache?.get(key) : undefined
    if (release) clearReleaseProof()
    if (saved && !result.value) result.value = withoutReleaseRecordingProof(saved)
    loading.value = !release || !result.value
    loadingMore.value = more
    failed.value = false
    limited.value = false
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
      const fresh = navigator.onLine ? updated : withoutReleaseRecordingProof(updated)
      if (!sameSnapshot(result.value, fresh)) result.value = fresh
      if (release) remember(cache, key, updated)
    } catch (reason) {
      if (!scope.active(attempt)) return
      if (isSessionInvalidated(reason)) {
        cache?.clear()
        result.value = undefined
      }
      if (isCollectionLimit(reason)) limited.value = true
      if (!release || !result.value) failed.value = true
    } finally {
      if (scope.active(attempt)) {
        loading.value = false
        loadingMore.value = false
        checkingLocal.value = false
      }
    }
  }

  watch([() => JSON.stringify(request()), revision, () => snapshots?.()], (next, previous) => {
    scope.invalidate()
    attemptedOffsets.clear()
    continuationBlocked.value = false
    continuousArtist.value = request()?.scope === 'artist' && continueArtistPages()
    if (next[0] !== previous?.[0] || next[2] !== previous?.[2]) result.value = undefined
    failed.value = false
    limited.value = false
    loading.value = false
    loadingMore.value = false
    checkingLocal.value = false
    if (request()) void load()
  }, { immediate: true, flush: 'sync' })

  watch([result, loading, failed, limited], ([page, busy, problem, bound]) => {
    if (request()?.scope !== 'artist' || !continueArtistPages()) return
    continuousArtist.value = true
    const next = page?.next_offset
    if (busy || next == null || continuationBlocked.value) return
    // Preserve already displayed releases; stop on failures or repeating
    // offsets rather than issuing an unbounded series of provider requests.
    if (problem || bound || attemptedOffsets.has(next) || attemptedOffsets.size >= 512) {
      continuationBlocked.value = true
      return
    }
    void load(true)
  }, { flush: 'post' })

  return { result, loading, loadingMore, checkingLocal, failed, limited, load, artistMore, artistMoreRetry }
}
