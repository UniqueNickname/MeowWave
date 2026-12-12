import type { RecommendationStream } from '../src/shared/platform/recommendations'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { effectScope, nextTick } from 'vue'
import { usePlaybackContext } from '../src/entities/playback-queue'
import { useRadioPlayback } from '../src/features/recommendations'
import { nextRecommendationRadio, prepareDiscoveryRadioArtist, startRecommendationRadio } from '../src/shared/platform/recommendations'

vi.mock('../src/shared/platform/recommendations', () => ({
  nextRecommendationRadio: vi.fn(),
  prepareDiscoveryRadioArtist: vi.fn(),
  startRecommendationRadio: vi.fn(),
}))

function recording(id: string) {
  return { id, title: id, version_kind: 'unknown', added_at: '2026-12-12T00:00:00Z', artists: [] }
}

function batch(id: string, revision: number, ids: string[]): RecommendationStream {
  return {
    id,
    revision,
    state: 'ready',
    expires_at: '2026-12-13T00:00:00Z',
    items: ids.map((recordingId, position) => ({
      recording_id: recordingId,
      recording: recording(recordingId),
      position,
      provider_source_ids: [],
      scoring_source: { kind: 'metadata' },
    })),
  }
}

function setup() {
  const scope = effectScope()
  const model = scope.run(() => {
    const playback = usePlaybackContext(() => [])
    const play = vi.fn(async (item) => {
      playback.sequence.select(item.id)
      return true
    })
    return { playback, radio: useRadioPlayback(playback, play, vi.fn()) }
  })!
  const keys = () => model.playback.context.value.map(({ track }) => track.kind === 'catalog' && track.recording.id)
  return { ...model, keys, dispose: () => scope.stop() }
}

describe('recommendation radio', () => {
  beforeEach(() => vi.resetAllMocks())

  it('refills once when fewer than three tracks remain', async () => {
    vi.mocked(startRecommendationRadio).mockResolvedValue(batch('station-one', 1, ['a', 'b', 'c']))
    vi.mocked(nextRecommendationRadio).mockResolvedValue(batch('station-one', 2, ['d', 'e', 'f', 'g', 'h']))
    const { radio, keys, dispose } = setup()
    await radio.start('artist', 'artist-one')
    await nextTick()
    expect(nextRecommendationRadio).toHaveBeenCalledExactlyOnceWith('station-one', 1, expect.any(String))
    expect(keys()).toEqual(['a', 'b', 'c', 'd', 'e', 'f', 'g', 'h'])
    dispose()
  })

  it('plays the remaining tracks and stops requesting after a partial refill', async () => {
    vi.mocked(startRecommendationRadio).mockResolvedValue(batch('station-one', 1, ['a', 'b', 'c']))
    vi.mocked(nextRecommendationRadio).mockResolvedValue({
      ...batch('station-one', 2, ['b', 'd']),
      state: 'partial',
    })
    const { radio, keys, dispose } = setup()
    await radio.start('recording', 'a')
    await nextTick()
    expect(keys()).toEqual(['a', 'b', 'c', 'd'])
    expect(await radio.next()).toBe(true)
    expect(await radio.next()).toBe(true)
    expect(await radio.next()).toBe(true)
    expect(await radio.next()).toBe(false)
    expect(await radio.next()).toBe(false)
    expect(nextRecommendationRadio).toHaveBeenCalledTimes(1)
    dispose()
  })

  it('discards a late refill after manual playback replaces the context', async () => {
    let resolve!: (batch: RecommendationStream) => void
    const delayed = new Promise<RecommendationStream>(done => { resolve = done })
    vi.mocked(startRecommendationRadio).mockResolvedValue(batch('station-one', 1, ['a', 'b', 'c']))
    vi.mocked(nextRecommendationRadio).mockReturnValue(delayed)
    const { radio, playback, keys, dispose } = setup()
    await radio.start('recording', 'a')
    await nextTick()
    playback.begin([{ kind: 'catalog', recording: recording('manual') }], 0)
    resolve(batch('station-one', 2, ['d', 'e', 'f', 'g', 'h']))
    await nextTick()
    await delayed
    expect(keys()).toEqual(['manual'])
    expect(nextRecommendationRadio).toHaveBeenCalledTimes(1)
    dispose()
  })

  it('keeps the most recently requested station when starts finish out of order', async () => {
    let resolve!: (batch: RecommendationStream) => void
    const first = new Promise<RecommendationStream>(done => { resolve = done })
    vi.mocked(startRecommendationRadio).mockReturnValueOnce(first)
      .mockResolvedValueOnce(batch('station-two', 1, ['j', 'k', 'l', 'm']))
    const { radio, keys, dispose } = setup()
    const old = radio.start('artist', 'artist-one')
    await radio.start('artist', 'artist-two')
    resolve(batch('station-one', 1, ['a', 'b', 'c']))
    await old
    expect(keys()).toEqual(['j', 'k', 'l', 'm'])
    expect(nextRecommendationRadio).not.toHaveBeenCalled()
    dispose()
  })

  it('starts a station with the canonical ID of the external artist', async () => {
    vi.mocked(prepareDiscoveryRadioArtist).mockResolvedValue('catalog-artist')
    vi.mocked(startRecommendationRadio).mockResolvedValue(batch('station-one', 1, ['a', 'b', 'c', 'd']))
    const { radio, keys, dispose } = setup()
    await radio.start('discovery_artist', '101')
    expect(prepareDiscoveryRadioArtist).toHaveBeenCalledExactlyOnceWith('101')
    expect(startRecommendationRadio).toHaveBeenCalledExactlyOnceWith('artist', 'catalog-artist', expect.any(String))
    expect(keys()).toEqual(['a', 'b', 'c', 'd'])
    dispose()
  })
})
