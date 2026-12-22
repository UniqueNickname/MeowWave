import type { DiscoveryAlbum, DiscoveryResult } from '../src/shared/platform'
import { describe, expect, it, vi } from 'vitest'
import { effectScope, ref } from 'vue'
import { useArtistReleasePlayback } from '../src/features/discover-music/model/useArtistReleasePlayback'
import { discoverCatalog } from '../src/shared/platform'

vi.mock('../src/shared/platform', () => ({ discoverCatalog: vi.fn(), readCatalogPage: vi.fn() }))

const artist = { id: 'artist', name: 'Artist', artwork: null }
const album: DiscoveryAlbum = { id: 'release', title: 'Release', artist, artwork: null }
function page(id: string, next_offset: number | null): DiscoveryResult {
  return { artists: [artist], albums: [album], tracks: [{ id, title: id, artist, album, duration_ms: 1000, explicit: false }], partial: false, next_offset }
}

describe('artist card release playback', () => {
  it('plays the entire selected release in order, including continuation pages', async () => {
    const scope = effectScope()
    const play = vi.fn()
    const error = vi.fn()
    vi.mocked(discoverCatalog).mockImplementation(async request => request.offset === 0 ? page('first', 80) : page('second', null))
    try {
      const state = scope.run(() => useArtistReleasePlayback(() => 'artist', () => undefined, () => [], play, error))!
      await state.start({ kind: 'discovery', album })
      expect(play).toHaveBeenCalledExactlyOnceWith([
        expect.objectContaining({ kind: 'discovery', track: expect.objectContaining({ id: 'first' }) }),
        expect.objectContaining({ kind: 'discovery', track: expect.objectContaining({ id: 'second' }) }),
      ])
      expect(error).not.toHaveBeenCalled()
    } finally {
      scope.stop()
      vi.resetAllMocks()
    }
  })

  it('cancels a read when the user navigates to another artist', async () => {
    const scope = effectScope()
    const identity = ref('artist')
    const play = vi.fn()
    const error = vi.fn()
    let finish!: (value: DiscoveryResult) => void
    const deferred = new Promise<DiscoveryResult>(resolve => { finish = resolve })
    vi.mocked(discoverCatalog).mockReturnValue(deferred)
    try {
      const state = scope.run(() => useArtistReleasePlayback(() => identity.value, () => undefined, () => [], play, error))!
      const playback = state.start({ kind: 'discovery', album })
      await vi.waitFor(() => expect(discoverCatalog).toHaveBeenCalled())
      identity.value = 'other'
      finish(page('old', null))
      await playback
      expect(play).not.toHaveBeenCalled()
      expect(error).not.toHaveBeenCalled()
      expect(state.busy.value).toBe(false)
    } finally {
      scope.stop()
      vi.resetAllMocks()
    }
  })
})
