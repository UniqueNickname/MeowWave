import type { DiscoveryTrack, ExternalTrack } from '../src/shared/platform'
import { invoke } from '@tauri-apps/api/core'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { prefetchDiscoveryTrack } from '../src/features/discover-music/model/prefetchDiscoveryTrack'
import { resolveDiscoveryTrack } from '../src/features/discover-music/model/resolveDiscoveryTrack'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn(), isTauri: () => true }))

const track: DiscoveryTrack = { id: '123', title: 'Song', artist: { id: '456', name: 'Artist', artwork: null }, album: null, duration_ms: 180000, explicit: false }
const source: ExternalTrack = { provider: 'hitmoz', external_id: '789', title: 'Song', channel: 'Artist', duration_ms: 180000 }
const fallback: ExternalTrack = { ...source, provider: 'hitmos_fm', external_id: '987' }
const key = { id: '123', artist: 'Artist', title: 'Song', duration_ms: 180000 }

beforeEach(() => {
  vi.mocked(invoke).mockReset()
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === 'discovery_source_hint') return null
    if (command === 'search_music') return (args as { provider: string }).provider === 'hitmoz' ? [source] : [fallback]
    if (command === 'match_discovery_candidates') return (args as { tracks: ExternalTrack[] }).tracks
    if (command === 'check_music_source') return true
    return null
  })
})

describe('profile source hints', () => {
  it('uses the release title to find a soundtrack upload after ordinary searches fail', async () => {
    const release = { ...track, album: { id: '52', title: 'Example Game Original Soundtrack', artist: track.artist, artwork: null } }
    const upload = { ...source, provider: 'youtube', external_id: 'abcdefghijk', title: 'Example Game Original Soundtrack - Song', channel: 'Game music archive' }
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'search_music') {
        return (args as { query: string }).query === 'Song Example Game Original Soundtrack' ? [upload] : []
      }
      if (command === 'match_discovery_candidates') {
        const { candidate, tracks } = args as { candidate: { album?: string }; tracks: ExternalTrack[] }
        return candidate.album === release.album.title ? tracks : []
      }
      return null
    })
    const accept = vi.fn(async () => true)
    expect(await resolveDiscoveryTrack(release, accept, () => true)).toBe(true)
    expect(accept).toHaveBeenCalledWith(upload)
    expect(invoke).toHaveBeenCalledWith('search_music', {
      provider: 'youtube', query: 'Song Example Game Original Soundtrack',
    })
  })

  it('automatically retries a localized ATLUS soundtrack title without changing display metadata', async () => {
    const selected: DiscoveryTrack = { ...track, title: 'Normal -jingle-', artist: { ...track.artist, name: 'ATLUS Sound Team' }, duration_ms: 49000 }
    const aliases = [{ title: '通常 -jingle-', artist: 'ATLUS Sound Team' }]
    const upload: ExternalTrack = { provider: 'youtube', external_id: 'abcdefghijk', title: '通常 -jingle-', channel: 'ATLUS Sound Team', duration_ms: 49000 }
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'catalog_discovery') return { tracks: [{ ...selected, search_aliases: aliases }] }
      if (command === 'search_music') {
        return (args as { query: string; provider: string }).query === 'ATLUS Sound Team 通常 -jingle-'
          && (args as { provider: string }).provider === 'youtube' ? [upload] : []
      }
      if (command === 'match_discovery_candidates') {
        const { candidate, tracks } = args as { candidate: { search_aliases?: typeof aliases }; tracks: ExternalTrack[] }
        return candidate.search_aliases?.some(alias => alias.title === upload.title) ? tracks : []
      }
      return null
    })
    const accept = vi.fn(async () => true)
    expect(await resolveDiscoveryTrack(selected, accept, () => true)).toBe(true)
    expect(accept).toHaveBeenCalledExactlyOnceWith(upload)
    expect(invoke).toHaveBeenCalledWith('catalog_discovery', { request: { scope: 'recording_aliases', id: selected.id, offset: 0 } })
    expect(invoke).toHaveBeenCalledWith('remember_discovery_source', {
      candidate: { id: selected.id, title: selected.title, artist: selected.artist.name, duration_ms: selected.duration_ms, search_aliases: aliases },
      track: upload,
    })
  })

  it('tries the persisted source before doing any provider search', async () => {
    vi.mocked(invoke).mockResolvedValueOnce(source)
    const accept = vi.fn(async () => true)
    expect(await resolveDiscoveryTrack(track, accept, () => true)).toBe(true)
    expect(accept).toHaveBeenCalledWith(source)
    expect(invoke).not.toHaveBeenCalledWith('search_music', expect.anything())
    expect(invoke).toHaveBeenCalledWith('remember_discovery_source', { candidate: key, track: source })
  })

  it('falls back from a stale hint, without trying the same source twice', async () => {
    vi.mocked(invoke).mockResolvedValueOnce(source)
    const accept = vi.fn(async (candidate: ExternalTrack) => candidate.provider === 'hitmos_fm')
    expect(await resolveDiscoveryTrack(track, accept, () => true)).toBe(true)
    expect(accept.mock.calls.map(([candidate]) => candidate)).toEqual([source, fallback])
    expect(invoke).toHaveBeenCalledWith('remember_discovery_source', { candidate: key, track: fallback })
  })

  it('reports the difference between unmatched metadata and failed audio', async () => {
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'search_music') {
        return (args as { provider: string }).provider === 'hitmoz'
          ? [{ ...source, title: 'Different song' }]
          : [fallback]
      }
      if (command === 'match_discovery_candidates') {
        return (args as { tracks: ExternalTrack[] }).tracks.filter(item => item.title === track.title)
      }
      return null
    })
    const accept = vi.fn(async () => false)
    expect(await resolveDiscoveryTrack(track, accept, () => true)).toBe(false)
    expect(invoke).toHaveBeenCalledWith('report_music_resolution', {
      provider: 'hitmoz', candidates: 1, matched: 0, accepted: false,
    })
    expect(invoke).toHaveBeenCalledWith('report_music_resolution', {
      provider: 'hitmos_fm', candidates: 1, matched: 1, accepted: false,
    })
  })

  it('prefetches only direct HTTP audio candidates and remembers a successful probe', async () => {
    await prefetchDiscoveryTrack(track, () => true)
    expect(invoke).toHaveBeenCalledWith('search_music', { provider: 'hitmoz', query: 'Artist Song', background: true })
    expect(invoke).toHaveBeenCalledWith('check_music_source', { provider: 'hitmoz', externalId: '789', background: true })
    expect(invoke).toHaveBeenCalledWith('remember_discovery_source', { candidate: key, track: source })
    expect(vi.mocked(invoke).mock.calls.map(([command]) => command)).toEqual([
      'discovery_source_hint', 'search_music', 'match_discovery_candidates', 'check_music_source', 'remember_discovery_source',
    ])
  })

  it('does not continue a speculative job after the user leaves the page', async () => {
    let current = true
    vi.mocked(invoke).mockImplementation(async (command) => {
      if (command === 'discovery_source_hint') return null
      if (command === 'search_music') {
        current = false
        return [source]
      }
      return null
    })
    await prefetchDiscoveryTrack(track, () => current)
    expect(invoke).not.toHaveBeenCalledWith('check_music_source', expect.anything())
    expect(invoke).not.toHaveBeenCalledWith('remember_discovery_source', expect.anything())
  })
})
