import type { PlaybackTrack } from '../src/entities/playback-queue'
import type { AudioAction, AudioSnapshot, ExternalTrack, PlaybackTransport } from '../src/shared/platform'
import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { createPlatformAdapter } from '../src/shared/platform'
import { createPlaybackEngine } from '../src/widgets/local-player/model/playbackEngine'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn(), isTauri: () => true }))
vi.mock('@tauri-apps/api/event', () => ({ listen: vi.fn() }))
beforeEach(() => vi.clearAllMocks())

const snapshot: AudioSnapshot = {
  title: 'Song', state: 'playing', position_ms: 0, duration_ms: 5000, can_seek: true, volume: 1, generation: 8,
}
const source: ExternalTrack = { provider: 'soundcloud', external_id: 'verified', title: 'Song', channel: 'Artist', duration_ms: 5000 }
const recording = { id: 'recording', title: 'Song', artists: [], version_kind: 'original' }
const catalog: PlaybackTrack = { kind: 'catalog', recording }
const discovery: PlaybackTrack = {
  kind: 'discovery',
  track: { id: 'disc', title: 'Song', artist: { id: 'artist', name: 'Artist', artwork: null }, album: null, explicit: false, duration_ms: 5000 },
}
const context = { current: () => true, generation: 8, phase: vi.fn(), source: vi.fn() }

function fixture() {
  const unlisten = vi.fn()
  const playback = {
    control: vi.fn(async (_action: AudioAction) => snapshot),
    openRecording: vi.fn(async () => snapshot),
    openManaged: vi.fn(async (): Promise<AudioSnapshot | null> => null),
    openCatalog: vi.fn(async () => snapshot),
    openExternal: vi.fn(async () => snapshot),
    prepareCatalog: vi.fn(async () => true),
    checkSource: vi.fn(async () => true),
    readDiscoveryRecording: vi.fn(async (): Promise<typeof recording | null> => null),
    materializeDiscovery: vi.fn(async (): Promise<typeof recording> => { throw new Error('metadata missing') }),
    observeResolution: vi.fn<PlaybackTransport['observeResolution']>(async (phase) => {
      phase(7, 'searching')
      phase(8, 'searching')
      return unlisten
    }),
    sources: {
      readMusicSources: vi.fn<PlaybackTransport['sources']['readMusicSources']>(async () => ({
        scope_token: 'test', invalid_policy: false, providers: [], observed_domains: [], policy: { playback: {}, download: {} },
      })),
      discoverCatalog: vi.fn(async () => ({ artists: [], albums: [], tracks: [], partial: false, next_offset: null })),
      matchDiscoveryCandidates: vi.fn(async () => [source]),
      readDiscoverySource: vi.fn(async () => null),
      rememberDiscoverySource: vi.fn(async () => {}),
      reportMusicResolution: vi.fn(async () => {}),
      searchMusic: vi.fn<PlaybackTransport['sources']['searchMusic']>(async () => [source]),
      readTracePreference: vi.fn(async () => ({ enabled: false })),
      writeTrace: vi.fn(async () => {}),
    },
  } satisfies PlaybackTransport
  const platform = createPlatformAdapter(async () => ({ platform: 'windows', architecture: 'x86_64', version: 'test' }), { playback })
  return { platform, playback, engine: createPlaybackEngine(platform), unlisten }
}

describe('injected playback transport', () => {
  it('routes open, stop, seek and replayable events through bindings, without global IPC', async () => {
    const { engine, playback, unlisten } = fixture()
    expect(await engine.available()).toBe(true)
    expect(await engine.openRecording('recording')).toBe(snapshot)
    await engine.openManaged('recording', 8)
    await engine.stop('windows-track')
    await engine.control({ kind: 'seek', position_ms: 123 })
    await engine.control({ kind: 'snapshot', media_ack: { queue_id: 'media-queue', through: 2 } })
    expect(await engine.openTrack(catalog, context)).toBe(snapshot)
    expect(playback.openRecording).toHaveBeenCalledWith('recording')
    expect(playback.openManaged).toHaveBeenCalledWith('recording', 8)
    expect(playback.control.mock.calls.map(([action]) => action)).toEqual([
      { kind: 'stop', media_from: 'windows-track' }, { kind: 'seek', position_ms: 123 },
      { kind: 'snapshot', media_ack: { queue_id: 'media-queue', through: 2 } },
    ])
    expect(playback.openCatalog).toHaveBeenCalledWith('recording', 8, true, undefined)
    expect(context.phase.mock.calls).toEqual([['opening'], ['searching']])
    expect(unlisten).toHaveBeenCalledOnce()
    expect(invoke).not.toHaveBeenCalled()
    expect(listen).not.toHaveBeenCalled()
  })

  it('reuses the discovery policy for known Storage/local identities and unregistered sources', async () => {
    const { engine, playback } = fixture()
    playback.readDiscoveryRecording.mockResolvedValueOnce(recording)
    await expect(engine.openTrack(discovery, { ...context, savedId: 'recording' })).resolves.toBe(snapshot)
    expect(playback.openManaged).toHaveBeenCalledWith('recording', 8, undefined)
    expect(playback.openCatalog).toHaveBeenCalledWith('recording', 8, true, undefined)
    await expect(engine.prepare(discovery, 8, context.current)).resolves.toBe(true)
    expect(playback.prepareCatalog).toHaveBeenCalledWith('recording', 8, true)
    expect(playback.sources.searchMusic).not.toHaveBeenCalled()
    await expect(engine.prepare(discovery, 8, context.current)).resolves.toEqual(source)
    expect(playback.checkSource).toHaveBeenCalledWith(source, false, undefined, 'playback')
    expect(playback.sources.rememberDiscoverySource).toHaveBeenCalled()
    await expect(engine.openTrack(discovery, { ...context, preparedSource: source })).resolves.toBe(snapshot)
    expect(playback.openExternal).toHaveBeenCalledWith(source, 8, undefined)
    await expect(engine.openTrack(discovery, { ...context, current: () => false })).resolves.toBeNull()
    expect(playback.openExternal).toHaveBeenCalledOnce()
    expect(invoke).not.toHaveBeenCalled()
    expect(listen).not.toHaveBeenCalled()
  })

  it('materializes discovery metadata and leaves acquisition and prefetch to Storage', async () => {
    const { engine, playback } = fixture()
    playback.materializeDiscovery.mockResolvedValue(recording)
    await expect(engine.openTrack(discovery, context)).resolves.toBe(snapshot)
    await expect(engine.prepare(discovery, 8, context.current)).resolves.toBe(true)
    expect(playback.openCatalog).toHaveBeenCalledWith('recording', 8, true, undefined)
    expect(playback.prepareCatalog).toHaveBeenCalledWith('recording', 8, true)
    expect(playback.sources.searchMusic).not.toHaveBeenCalled()
    expect(playback.openExternal).not.toHaveBeenCalled()
    playback.openCatalog.mockRejectedValueOnce('PLAYBACK_STORAGE_PENDING')
    await expect(engine.openTrack(discovery, context)).rejects.toBe('PLAYBACK_STORAGE_PENDING')
    expect(playback.openExternal).not.toHaveBeenCalled()
  })

  it('rechecks playback settings before prefetch and opening a previously prepared source', async () => {
    const { engine, playback } = fixture()
    const youtube: ExternalTrack = { ...source, provider: 'youtube', external_id: 'abcdefghijk' }
    playback.sources.readMusicSources.mockResolvedValue({
      scope_token: 'test',
      invalid_policy: false,
      providers: [],
      observed_domains: [],
      policy: {
        playback: { youtube: { enabled: true, priority: 0 }, soundcloud: { enabled: false, priority: 1 } },
        download: { youtube: { enabled: false, priority: 1 }, soundcloud: { enabled: true, priority: 0 } },
      },
    })
    playback.sources.matchDiscoveryCandidates.mockResolvedValue([youtube])
    playback.sources.searchMusic.mockResolvedValue([youtube])
    await expect(engine.prepare(discovery, 8, context.current)).resolves.toEqual(youtube)
    expect(playback.checkSource).toHaveBeenCalledExactlyOnceWith(youtube, false, undefined, 'playback')
    await expect(engine.openTrack(discovery, { ...context, preparedSource: source })).resolves.toBe(snapshot)
    expect(playback.openExternal).toHaveBeenCalledExactlyOnceWith(youtube, 8, undefined)
    expect(playback.sources.searchMusic.mock.calls.every(([provider]) => provider === 'youtube_music')).toBe(true)
  })

  it('blocks new profile opens behind an in-flight stop from the previous owner', async () => {
    const { engine, playback, platform } = fixture()
    let finish!: (value: AudioSnapshot) => void
    playback.control.mockImplementationOnce(() => new Promise(resolve => { finish = resolve }))
    const closing = engine.stop()
    const incoming = createPlaybackEngine(platform).openManaged('new-profile', 9)
    await vi.waitFor(() => expect(playback.control).toHaveBeenCalledWith({ kind: 'stop' }))
    expect(playback.openManaged).not.toHaveBeenCalled()
    finish(snapshot)
    await closing
    await incoming
    expect(playback.openManaged).toHaveBeenCalledExactlyOnceWith('new-profile', 9)
  })
})

it('explains central restrictions when the only locally enabled source is blocked', async () => {
  const { engine, playback } = fixture()
  const off = { enabled: false, priority: null }
  playback.sources.readMusicSources.mockResolvedValue({
    policy: { playback: { youtube: off, soundcloud: off, hitmos_fm: off, bandcamp: off }, download: {} },
    skipped: { bandcamp: 'central_disabled' },
  })
  await expect(engine.openTrack(discovery, context)).rejects.toThrow('PLAYBACK_SOURCES_BLOCKED')
  expect(playback.sources.searchMusic).not.toHaveBeenCalled()
  expect(playback.openExternal).not.toHaveBeenCalled()
})
