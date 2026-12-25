import type { DiscoveryTrack, ExternalTrack } from '../src/shared/platform'
import { invoke } from '@tauri-apps/api/core'
import { beforeEach, expect, it, vi } from 'vitest'
import { submitDiscoveryAction } from '../src/features/discover-music/model/submitDiscoveryAction'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn(), isTauri: () => true }))

const track: DiscoveryTrack = {
  id: '123', title: 'Sneaky Snitch', artist: { id: '456', name: 'Kevin MacLeod', artwork: null },
  album: null, duration_ms: 136000, explicit: false,
}
const hit: ExternalTrack = {
  provider: 'hitmos_fm', external_id: '10438673', title: track.title, channel: track.artist.name, duration_ms: 136000,
}
const calls = vi.mocked(invoke)
beforeEach(() => { calls.mockReset() })

function setup(download: object, skipped = {}) {
  calls.mockImplementation(async (command, args) => {
    if (command === 'queue_discovery_download') throw new Error('EXTERNAL_PROVIDER_UNAVAILABLE')
    if (command === 'music_source_settings') return { policy: { download, playback: {} }, skipped }
    if (command === 'music_search_trace') return { enabled: true }
    if (command === 'search_music') return (args as { provider: string }).provider === 'hitmos_fm' ? [hit] : []
    if (command === 'match_discovery_candidates') return (args as { tracks: ExternalTrack[] }).tracks
    if (command === 'check_music_source') return true
    return null
  })
}
function searches() {
  return calls.mock.calls.filter(([command]) => command === 'search_music').map(([, args]) => (args as { provider: string }).provider)
}

it('downloads Sneaky Snitch via Hitmo after an empty SoundCloud search with YouTube disabled', async () => {
  setup({ youtube: { enabled: false } })
  expect(await submitDiscoveryAction(track, 'download', () => true)).toBe('external:hitmos_fm:10438673')
  expect(searches()).toEqual(['soundcloud', 'hitmos_fm'])
  expect(invoke).toHaveBeenCalledWith('search_music', expect.objectContaining({
    provider: 'hitmos_fm', query: 'Kevin MacLeod Sneaky Snitch', operation: 'download',
  }))
  expect(invoke).toHaveBeenCalledWith('check_music_source', expect.objectContaining({ provider: 'hitmos_fm', operation: 'download' }))
  expect(invoke).toHaveBeenCalledWith('music_search_trace', expect.objectContaining({
    event: expect.objectContaining({ stage: 'provider_search_skipped', provider: 'youtube', reason: 'local_disabled' }),
  }))
})

it('runs Hitmo first when ranked first and reports sources skipped after success', async () => {
  setup({ hitmos_fm: { priority: 0 }, soundcloud: { priority: 1 }, youtube: { enabled: false } })
  expect(await submitDiscoveryAction(track, 'download', () => true)).toBe('external:hitmos_fm:10438673')
  expect(searches()).toEqual(['hitmos_fm'])
  expect(invoke).toHaveBeenCalledWith('music_search_trace', expect.objectContaining({
    event: expect.objectContaining({ provider: 'soundcloud', reason: 'source_selected' }),
  }))
})

it('reports each denial even when the plan has no queries', async () => {
  setup({ hitmos_fm: { enabled: false }, soundcloud: { enabled: false }, youtube: { enabled: false } }, { hitmos_fm: 'central_disabled' })
  await submitDiscoveryAction(track, 'download', () => true)
  expect(searches()).toEqual([])
  expect(invoke).toHaveBeenCalledWith('music_search_trace', expect.objectContaining({
    event: expect.objectContaining({ provider: 'hitmos_fm', operation: 'download', reason: 'central_disabled' }),
  }))
})

it('sends a materialized discovery track directly to Storage without any provider probes', async () => {
  calls.mockImplementation(async (command) => {
    if (command === 'queue_discovery_download') return 'storage'
    throw new Error(`unexpected client action: ${command}`)
  })
  expect(await submitDiscoveryAction(track, 'download', () => true)).toBe('storage')
  expect(invoke).toHaveBeenCalledExactlyOnceWith('queue_discovery_download', { discoveryId: track.id })
})
