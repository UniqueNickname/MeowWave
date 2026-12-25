import type { PlaybackTrack } from '../src/entities/playback-queue'
import type { AudioSnapshot } from '../src/shared/platform'
import { invoke } from '@tauri-apps/api/core'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { effectScope, nextTick } from 'vue'
import { usePlaybackContext } from '../src/entities/playback-queue'
import { createPlatformAdapter } from '../src/shared/platform'
import { createPlaybackEngine } from '../src/widgets/local-player/model/playbackEngine'
import { useQueueSourcePrefetch } from '../src/widgets/local-player/model/useQueueSourcePrefetch'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn(), isTauri: () => true }))

const id = '00000000-0000-4000-8000-000000000001'
const recording = { id, title: 'Memories of the City (P3R ver.)', artists: [], version_kind: 'original' }
const entry: PlaybackTrack = {
  kind: 'discovery',
  track: { id: '123', title: recording.title, artist: { id: '1', name: 'ATLUS Sound Team', artwork: null },
    album: null, duration_ms: 182000, explicit: false },
}
const engine = createPlaybackEngine(createPlatformAdapter(async () => ({ platform: 'windows', architecture: 'x86_64', version: 'test' })))
const opened: AudioSnapshot = { title: recording.title, state: 'playing', position_ms: 0, duration_ms: 182000, can_seek: true, volume: 1 }
const options = () => ({ generation: 1, current: () => true, phase: vi.fn(), source: vi.fn() })

beforeEach(() => {
  vi.mocked(invoke).mockReset()
  vi.mocked(invoke).mockImplementation(async (command) => {
    if (command === 'player_recording') return recording
    if (command === 'audio_open_catalog_source') return opened
    if (command === 'audio_prefetch_catalog_source') return true
    return null
  })
})

describe('known discovery playback', () => {
  it('opens known catalog audio before provider search even without an inventory snapshot', async () => {
    expect(await engine.openTrack(entry, options())).toEqual(opened)
    expect(invoke).toHaveBeenCalledWith('player_recording', { discoveryId: '123' })
    expect(invoke).toHaveBeenCalledWith('audio_open_catalog_source', { recordingId: id, generation: 1, searchUnregistered: true })
    expect(invoke).not.toHaveBeenCalledWith('search_music', expect.anything())
    expect(invoke).not.toHaveBeenCalledWith('audio_open_external', expect.anything())
  })

  it('checks Storage after the saved local file fails', async () => {
    expect(await engine.openTrack(entry, { ...options(), savedId: id })).toEqual(opened)
    expect(invoke).toHaveBeenCalledWith('audio_open_managed', { recordingId: id, generation: 1 })
    expect(invoke).toHaveBeenCalledWith('audio_open_catalog_source', { recordingId: id, generation: 1, searchUnregistered: true })
    expect(invoke).not.toHaveBeenCalledWith('search_music', expect.anything())
  })

  it('prepares known catalog audio instead of probing external discovery providers', async () => {
    const scope = effectScope()
    try {
      scope.run(() => {
        const playback = usePlaybackContext(() => [])
        playback.begin([{ kind: 'catalog', recording: { ...recording, id: 'first', version_kind: 'original' } }, entry], 0)
        useQueueSourcePrefetch(playback, () => ({ profile: 'one', generation: 1, downloaded: new Set(), downloads: [] }), engine.prepare)
      })
      await nextTick()
      await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith('audio_prefetch_catalog_source', { recordingId: id, generation: 1 }))
      expect(invoke).not.toHaveBeenCalledWith('search_music', expect.anything())
      expect(invoke).not.toHaveBeenCalledWith('check_music_source', expect.anything())
    } finally {
      scope.stop()
    }
  })
})
