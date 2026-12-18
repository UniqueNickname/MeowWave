import type { CatalogTrack, PlaybackTransport } from '../src/shared/platform'
import { describe, expect, it, vi } from 'vitest'
import { catalogPlaybackSelection, catalogPlaybackTracks } from '../src/entities/playback-queue'
import { openPlaybackAudio } from '../src/widgets/local-player/model/openPlaybackAudio'
import { preparePlaybackSource } from '../src/widgets/local-player/model/preparePlaybackSource'
import { sourcePrefetchCandidates } from '../src/widgets/local-player/model/useQueueSourcePrefetch'

const recording = (id: string): CatalogTrack => ({ id, title: id, artists: [], version_kind: 'unknown' })

describe('device snapshot playback', () => {
  it('excludes non-local tracks and never searches for an audio file removed since rendering', async () => {
    const tracks = [recording('a'), recording('b'), recording('c')]
    const saved = new Set(['b', 'c'])
    expect(catalogPlaybackSelection(tracks, 0, saved)).toBeUndefined()
    expect(catalogPlaybackSelection(tracks, 2, saved)).toEqual({ tracks: tracks.slice(1), index: 1 })
    const [entry] = catalogPlaybackTracks([tracks[1]!], { localOnly: true })
    const openManaged = vi.fn(async () => null)
    const openCatalog = vi.fn()
    const prepareCatalog = vi.fn()
    const transport = { openManaged, openCatalog, prepareCatalog } as unknown as PlaybackTransport
    const current = () => true
    await expect(openPlaybackAudio(transport, entry!, { current, generation: 8, phase: vi.fn(), source: vi.fn() })).resolves.toBeNull()
    expect(openManaged).toHaveBeenCalledWith('b', 8, undefined)
    expect(openCatalog).not.toHaveBeenCalled()
    expect(sourcePrefetchCandidates([{ id: 'id', track: entry! }], {
      profile: 'p', downloaded: new Set(), downloads: [],
    })).toEqual([])
    expect(await preparePlaybackSource(transport, entry!, 8, current)).toBe(true)
    expect(prepareCatalog).not.toHaveBeenCalled()
  })
})
