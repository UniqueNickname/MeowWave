import type { RadioView } from '../src/features/recommendations'
import type { RecommendationStream } from '../src/shared/platform/recommendations'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { createApp, effectScope, h, nextTick, ref } from 'vue'
import { usePlaybackContext } from '../src/entities/playback-queue'
import { hasActiveRadioView, RadioPage, useRadioPlayback, useRadioPreview } from '../src/features/recommendations'
import { useRecommendationHome } from '../src/features/recommendations/model/useRecommendationHome'
import { createAppI18n } from '../src/shared/i18n'
import { readDiscoveryArtwork } from '../src/shared/platform/discovery'
import { nextRecommendationRadio, prepareDiscoveryRadioArtist, readRecommendationCollections, readRecommendationItems, readRecommendationStations, startRecommendationRadio, startRecommendationWave } from '../src/shared/platform/recommendations'

vi.mock('../src/shared/platform/recommendations', () => ({
  nextRecommendationRadio: vi.fn(),
  prepareDiscoveryRadioArtist: vi.fn(),
  readRecommendationCollections: vi.fn(),
  readRecommendationItems: vi.fn(),
  readRecommendationStations: vi.fn(),
  startRecommendationRadio: vi.fn(),
  startRecommendationWave: vi.fn(),
}))

vi.mock(import('../src/shared/platform/discovery'), async importOriginal => ({
  ...await importOriginal(),
  readDiscoveryArtwork: vi.fn(),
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

function setup(unavailable: string[] = []) {
  const scope = effectScope()
  const model = scope.run(() => {
    const playback = usePlaybackContext(() => [])
    const play = vi.fn(async (item) => {
      playback.sequence.select(item.id)
      return item.track.kind !== 'catalog' || !unavailable.includes(item.track.recording.id)
    })
    return { playback, play, preview: useRadioPreview(), radio: useRadioPlayback(playback, play, vi.fn()) }
  })!
  const keys = () => model.playback.context.value.map(({ track }) => track.kind === 'catalog' && track.recording.id)
  return { ...model, keys, dispose: () => scope.stop() }
}

describe('recommendation radio', () => {
  beforeEach(() => vi.resetAllMocks())

  it('loads another station without touching current radio, then plays a chosen track from that exact preview', async () => {
    const { radio, preview, keys, play, playback, dispose } = setup()
    vi.mocked(startRecommendationRadio)
      .mockResolvedValueOnce({ ...batch('current', 1, ['playing', 'queued']), snapshot_revision: 1 })
      .mockResolvedValueOnce({ ...batch('preview', 1, ['a', 'b']), snapshot_revision: 4 })
    try {
      await radio.start('recording', 'first')
      const revision = playback.revision.value
      await preview.open('artist', 'second', 'Second station')
      expect(preview.view.value?.snapshot?.rows).toHaveLength(2)
      expect(radio.view.value.seedId).toBe('first')
      expect(keys()).toEqual(['playing', 'queued'])
      expect(playback.revision.value).toBe(revision)
      expect(play).toHaveBeenCalledTimes(1)
      await radio.start('artist', 'second', 'Second station', undefined, undefined, { batch: preview.batch.value!, index: 1 })
      expect(keys()).toEqual(['a', 'b'])
      expect(radio.view.value.current?.track).toMatchObject({ recording: { id: 'b' } })
      expect(radio.view.value.snapshot?.revision).toBe(4)
      expect(startRecommendationRadio).toHaveBeenCalledTimes(2)
      expect(play).toHaveBeenCalledTimes(2)
    } finally {
      dispose()
    }
  })

  it('shows preparation immediately and ignores an older seed resolved after a new station starts', async () => {
    const { radio, dispose } = setup()
    let resolveSeed!: (id: string) => void
    const prepare = new Promise<string>((resolve) => { resolveSeed = resolve })
    vi.mocked(startRecommendationRadio).mockResolvedValue({ ...batch('new', 1, ['new-song']), snapshot_revision: 1 })
    try {
      const pending = radio.startPrepared('Pending song', () => prepare)
      expect(radio.view.value).toMatchObject({ title: 'Pending song', status: 'starting' })
      expect(radio.view.value.seedId).toBeUndefined()
      expect(startRecommendationRadio).not.toHaveBeenCalled()
      await radio.start('recording', 'new-seed', 'New station')
      resolveSeed('old-seed')
      await pending
      expect(startRecommendationRadio).toHaveBeenCalledExactlyOnceWith('recording', 'new-seed', expect.any(String))
      expect(radio.view.value.seedId).toBe('new-seed')
    } finally {
      dispose()
    }
  })

  it('can retry failed metadata resolution without leaving the station view', async () => {
    const { radio, dispose } = setup()
    const prepare = vi.fn<() => Promise<string>>().mockRejectedValueOnce(new Error('Unavailable')).mockResolvedValue('resolved')
    vi.mocked(startRecommendationRadio).mockResolvedValue({ ...batch('stream', 1, ['resolved']), snapshot_revision: 1 })
    try {
      await radio.startPrepared('Pending song', prepare)
      expect(radio.view.value.status).toBe('error')
      expect(startRecommendationRadio).not.toHaveBeenCalled()
      radio.retry()
      expect(radio.view.value.status).toBe('starting')
      await vi.waitFor(() => expect(radio.view.value.snapshot?.rows).toHaveLength(1))
      expect(prepare).toHaveBeenCalledTimes(2)
      expect(startRecommendationRadio).toHaveBeenCalledExactlyOnceWith('recording', 'resolved', expect.any(String))
    } finally {
      dispose()
    }
  })

  it('keeps the stable wave identity in initial and refilled listening events', async () => {
    const streamId = 'a56edc81-c41c-4c7e-a5c5-c28de980176a'
    vi.mocked(startRecommendationWave).mockResolvedValue(batch(streamId, 1, ['a', 'b', 'c']))
    vi.mocked(nextRecommendationRadio).mockResolvedValue(batch(streamId, 2, ['d', 'e']))
    const { radio, playback, dispose } = setup()
    try {
      await radio.startWave('My Wave')
      await vi.waitFor(() => expect(playback.context.value).toHaveLength(5))
      for (const { track } of playback.context.value) expect(track.listeningContext).toEqual({ kind: 'wave', id: streamId })
    } finally {
      dispose()
    }
  })

  it('plays a fixed snapshot to its end without asking the server for another batch', async () => {
    vi.mocked(startRecommendationRadio).mockResolvedValue({
      ...batch('fixed-station', 1, ['a', 'b', 'c']),
      snapshot_revision: 7,
      target_size: 50,
      state: 'partial',
    })
    const { radio, dispose } = setup()
    await radio.start('recording', 'seed')
    expect(await radio.next(true)).toBe(true)
    expect(await radio.next(true)).toBe(true)
    expect(await radio.next(true)).toBe(false)
    expect(radio.view.value.status).toBe('ended')
    expect(nextRecommendationRadio).not.toHaveBeenCalled()
    dispose()
  })

  it('retains the complete fixed station after skips and replays without fetching another snapshot', async () => {
    const ids = Array.from({ length: 50 }, (_, index) => `track-${index}`)
    vi.mocked(startRecommendationRadio).mockResolvedValue({
      ...batch('fixed-station', 1, ids),
      snapshot_revision: 7,
      target_size: 50,
    })
    const { radio, keys, dispose } = setup([ids[0]!])
    try {
      await radio.start('artist', 'seed')
      expect(radio.view.value.snapshot?.rows).toHaveLength(50)
      expect(radio.view.value.current?.track).toMatchObject({ recording: { id: ids[1] } })
      await radio.replay(true)
      expect(keys()).toEqual(ids)
      expect(radio.view.value.snapshot?.rows.map(({ track }) => track.kind === 'catalog' && track.recording.id)).toEqual(ids)
      expect(startRecommendationRadio).toHaveBeenCalledTimes(1)
      expect(nextRecommendationRadio).not.toHaveBeenCalled()
    } finally {
      dispose()
    }
  })

  it('refills once when fewer than three tracks remain', async () => {
    vi.mocked(startRecommendationWave).mockResolvedValue(batch('station-one', 1, ['a', 'b', 'c']))
    vi.mocked(nextRecommendationRadio).mockResolvedValue(batch('station-one', 2, ['d', 'e', 'f', 'g', 'h']))
    const { radio, keys, dispose } = setup()
    await radio.startWave('Station')
    await nextTick()
    expect(nextRecommendationRadio).toHaveBeenCalledExactlyOnceWith('station-one', 1, expect.any(String))
    expect(keys()).toEqual(['a', 'b', 'c', 'd', 'e', 'f', 'g', 'h'])
    dispose()
  })

  it('plays the remaining tracks and stops requesting after a partial refill', async () => {
    vi.mocked(startRecommendationWave).mockResolvedValue(batch('station-one', 1, ['a', 'b', 'c']))
    vi.mocked(nextRecommendationRadio).mockResolvedValue({
      ...batch('station-one', 2, ['b', 'd']),
      state: 'partial',
    })
    const { radio, keys, dispose } = setup()
    await radio.startWave('Station')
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
    vi.mocked(startRecommendationWave).mockResolvedValue(batch('station-one', 1, ['a', 'b', 'c']))
    vi.mocked(nextRecommendationRadio).mockReturnValue(delayed)
    const { radio, playback, keys, dispose } = setup()
    await radio.startWave('Station')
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

  it('refills a one-track launch and separates actual plays from unavailable and upcoming tracks', async () => {
    vi.mocked(startRecommendationWave).mockResolvedValue({
      ...batch('station-one', 1, ['seed']),
      state: 'partial',
    })
    vi.mocked(nextRecommendationRadio).mockResolvedValue({
      ...batch('station-one', 2, ['unavailable', 'next', 'later']),
      state: 'partial',
    })
    const { radio, dispose } = setup(['unavailable'])
    await radio.startWave('Station')
    await nextTick()
    expect(radio.view.value.title).toBe('Station')
    expect(radio.view.value.played).toEqual([])
    expect(radio.view.value.upcoming).toHaveLength(3)

    expect(await radio.next(true)).toBe(true)
    expect(radio.view.value.current?.track).toMatchObject({ recording: { id: 'next' } })
    expect(radio.view.value.played.map(item => item.track)).toEqual([
      expect.objectContaining({ recording: expect.objectContaining({ id: 'seed' }) }),
    ])
    expect(radio.view.value.upcoming).toHaveLength(1)
    expect(await radio.next(true)).toBe(true)
    expect(await radio.next(true)).toBe(false)
    expect(radio.view.value.played).toHaveLength(3)
    expect(radio.view.value.status).toBe('ended')
    expect(nextRecommendationRadio).toHaveBeenCalledTimes(1)
    dispose()
  })

  it('displays track metadata and reveals the history when a track has played', async () => {
    const item = (id: string) => ({ id, track: { kind: 'catalog' as const, recording: recording(id) } })
    const current = item('Current song')
    const next = item('Next song')
    const played = item('Earlier song')
    const coverUrl = 'https://cdn-images.dzcdn.net/images/cover/test/250x250.jpg'
    const cover = 'data:image/webp;base64,cover'
    vi.mocked(readDiscoveryArtwork).mockResolvedValue(cover)
    const stream = batch('display', 1, [current.id])
    stream.items[0] = {
      ...stream.items[0]!,
      recording: {
        ...recording(current.id),
        artists: [{ id: 'a', name: 'Catalog artist', alias_names: [] }],
        duration_ms: 187000,
      },
      display: { album_title: 'Provider album', artwork_url: coverUrl },
    }
    vi.mocked(startRecommendationRadio).mockResolvedValue(stream)
    vi.mocked(nextRecommendationRadio).mockResolvedValue({ ...batch('display', 2, []), state: 'exhausted' })
    const { radio, dispose } = setup()
    await radio.start('recording', current.id)
    const station = ref<RadioView>({
      title: 'Test station', status: 'ready', current: radio.view.value.current, played: [], upcoming: [next],
    })
    const play = vi.fn()
    const element = document.createElement('div')
    const app = createApp({
      render: () => h(RadioPage, {
        station: station.value,
        downloads: [{ recording_id: next.id, title: next.id, artist: 'Local artist', album: 'Local album', duration_ms: 65000, size_bytes: 500 }],
        playing: true, onPlay: play,
      }),
    }).use(createAppI18n('en'))
    app.mount(element)
    try {
      expect(element.textContent).not.toContain('Played')
      for (const metadata of ['Catalog artist', 'Provider album', '3:07', 'Local artist', 'Local album', '1:05']) {
        expect(element.textContent).toContain(metadata)
      }
      await vi.waitFor(() => expect(element.querySelector('img')?.getAttribute('src')).toBe(cover))
      expect(readDiscoveryArtwork).toHaveBeenCalledExactlyOnceWith(coverUrl, false)
      station.value.played = [played]
      await nextTick()
      const sections = [...element.querySelectorAll('#radio-page section')]
      expect(sections.map(section => section.querySelector('h2')?.textContent)).toEqual([
        'Now playing', 'Up next', 'Played',
      ])
      expect(sections.map(section => section.querySelector('strong')?.textContent?.trim())).toEqual([
        'Current song', 'Next song', 'Earlier song',
      ])
      expect(element.querySelector('button[aria-label="Next track"]')).toBeNull()
      sections[1]?.querySelector('button')?.click()
      expect(play).toHaveBeenCalledExactlyOnceWith(next)
    } finally {
      app.unmount()
      dispose()
    }
  })
})

it('keeps new mix tracks playable when only the collection list was served from cache', async () => {
  vi.mocked(readRecommendationCollections).mockImplementation(async kind => ({
    items: [{ id: kind, kind, slot: '2026-12-13', state: 'ready', published_at: '2026-12-13T00:00:00Z', config_version: 'recommendations-v4' }],
    has_more: false, cached: true,
  }))
  vi.mocked(readRecommendationItems).mockResolvedValue({
    items: batch('source', 1, ['online']).items, has_more: false,
  })
  vi.mocked(readRecommendationStations).mockResolvedValue({ items: [], has_more: false })
  const scope = effectScope()
  const model = scope.run(() => useRecommendationHome(() => 'profile', () => false))!
  try {
    await vi.waitFor(() => expect(model.mix.value).toHaveLength(1))
    expect(model.mixCached.value).toBe(false)
  } finally {
    scope.stop()
  }
})

it('keeps the active radio view during pause, start and refill, but not after an empty session ends', () => {
  for (const status of ['starting', 'ready', 'refilling'] as const) {
    expect(hasActiveRadioView({ status, played: [], upcoming: [] })).toBe(true)
  }
  for (const status of ['idle', 'ended', 'error'] as const) {
    expect(hasActiveRadioView({ status, played: [], upcoming: [] })).toBe(false)
  }
  expect(hasActiveRadioView()).toBe(false)
})


it('shows the selected radio track during audio resolution without recording failed preparation as played', async () => {
  vi.mocked(startRecommendationRadio).mockResolvedValue(batch('pending', 1, ['missing', 'next', 'later', 'last', 'tail']))
  const scope = effectScope()
  const resolvers: ((value: boolean) => void)[] = []
  const radio = scope.run(() => {
    const playback = usePlaybackContext(() => [])
    return useRadioPlayback(playback, () => new Promise<boolean>(resolve => resolvers.push(resolve)), vi.fn())
  })!
  try {
    const starting = radio.start('recording', 'missing')
    await vi.waitFor(() => expect(radio.view.value.current?.track).toMatchObject({ recording: { id: 'missing' } }))
    expect(radio.view.value.played).toEqual([])
    resolvers[0]!(false)
    await vi.waitFor(() => expect(radio.view.value.current?.track).toMatchObject({ recording: { id: 'next' } }))
    expect(radio.view.value.played).toEqual([])
    resolvers[1]!(true)
    await starting
    expect(radio.view.value.current?.track).toMatchObject({ recording: { id: 'next' } })
    expect(radio.view.value.played).toEqual([])
  } finally {
    scope.stop()
  }
})
