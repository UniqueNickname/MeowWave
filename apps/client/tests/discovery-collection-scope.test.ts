import type { DiscoveryRequest, DiscoveryResult } from '../src/shared/platform'
import { describe, expect, it, vi } from 'vitest'
import { effectScope, ref, shallowRef } from 'vue'
import { useCatalogDiscovery } from '../src/features/discover-music/model/useCatalogDiscovery'
import { CollectionCache, collectionWeight } from '../src/shared/collections'
import { discoverCatalog } from '../src/shared/platform'

vi.mock('../src/shared/platform', () => ({ discoverCatalog: vi.fn(), isSessionInvalidated: () => false }))

function album(id: string, partial = false, next_offset: number | null = null): DiscoveryResult {
  const artist = { id: 'artist', name: 'Artist', artwork: null }
  const release = { id, title: id, artist, artwork: null, release_type: 'album' }
  return {
    artists: [artist], albums: [release], partial, next_offset,
    tracks: [{ id, title: id, artist, album: release, duration_ms: 1000, explicit: false }],
  }
}

const snapshots = () => new CollectionCache<string, DiscoveryResult>(value => collectionWeight(value, value.tracks.length))

function deferred<T>() {
  let resolve!: (value: T) => void
  const promise = new Promise<T>(done => { resolve = done })
  return { promise, resolve }
}

describe('discovery collection scope', () => {
  it('ignores a late response from a previous route and profile', async () => {
    const scope = effectScope()
    const request = ref<DiscoveryRequest>({ scope: 'release', id: 'old' })
    const cache = shallowRef(snapshots())
    const old = deferred<DiscoveryResult>()
    vi.mocked(discoverCatalog).mockImplementation(async (query, localOnly) => {
      if (localOnly) throw new Error('no local snapshot')
      return query.id === 'old' ? old.promise : album('new')
    })
    try {
      const state = scope.run(() => useCatalogDiscovery(() => request.value, () => 0, () => cache.value))!
      await vi.waitFor(() => expect(discoverCatalog).toHaveBeenCalledWith(expect.objectContaining({ id: 'old' }), false, expect.any(AbortSignal)))
      cache.value = snapshots()
      request.value = { scope: 'release', id: 'new' }
      await vi.waitFor(() => expect(state.result.value?.tracks[0]?.id).toBe('new'))
      old.resolve(album('old'))
      await old.promise
      await Promise.resolve()
      expect(state.result.value?.tracks[0]?.id).toBe('new')
      expect(cache.value.get(JSON.stringify(request.value))?.tracks[0]?.id).toBe('new')
      expect(cache.value.usage().entries).toBe(1)
    } finally {
      scope.stop()
      vi.resetAllMocks()
    }
  })

  it('preserves a full local release when refresh returns partial data', async () => {
    const scope = effectScope()
    const remote = deferred<DiscoveryResult>()
    const cache = snapshots()
    vi.mocked(discoverCatalog).mockImplementation(async (_query, localOnly) => localOnly ? album('local') : remote.promise)
    try {
      const state = scope.run(() => useCatalogDiscovery(() => ({ scope: 'release', id: 'release' }), () => 0, () => cache))!
      await vi.waitFor(() => expect(state.result.value?.tracks[0]?.id).toBe('local'))
      remote.resolve(album('partial', true))
      await remote.promise
      await vi.waitFor(() => expect(discoverCatalog).toHaveBeenCalledTimes(2))
      expect(state.result.value?.tracks[0]?.id).toBe('local')
      expect(cache.get(JSON.stringify({ scope: 'release', id: 'release' }))?.partial).toBe(false)
    } finally {
      scope.stop()
      vi.resetAllMocks()
    }
  })

  it('does not cache a release with a repeating offset', async () => {
    const scope = effectScope()
    const cache = snapshots()
    vi.mocked(discoverCatalog).mockImplementation(async (_query, localOnly) => {
      if (localOnly) throw new Error('no local snapshot')
      return album('repeat', false, 1)
    })
    try {
      const state = scope.run(() => useCatalogDiscovery(() => ({ scope: 'release', id: 'release' }), () => 0, () => cache))!
      await vi.waitFor(() => expect(state.failed.value).toBe(true))
      expect(state.result.value).toBeUndefined()
      expect(cache.usage().entries).toBe(0)
      expect(discoverCatalog).toHaveBeenCalledTimes(3)
    } finally {
      scope.stop()
      vi.resetAllMocks()
    }
  })
})
