import type { DiscoveryTrack, ExternalTrack } from '../src/shared/platform'
import { invoke } from '@tauri-apps/api/core'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { matchAlbumPosition } from '../src/features/discover-music/model/resolveAlbumSource'
import { resolveDiscoveryTrack } from '../src/features/discover-music/model/resolveDiscoveryTrack'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn(), isTauri: () => true }))

const track: DiscoveryTrack = { id: '123', title: 'Song', artist: { id: '456', name: 'Artist', artwork: null }, album: null, duration_ms: 180000, explicit: false }
const source: ExternalTrack = { provider: 'hitmos_fm', external_id: '789', title: 'Song', channel: 'Artist', duration_ms: 180000 }
const fallback: ExternalTrack = { ...source, provider: 'soundcloud', external_id: '987' }
const key = { id: '123', artist: 'Artist', title: 'Song', duration_ms: 180000 }

beforeEach(() => {
  vi.mocked(invoke).mockReset()
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === 'discovery_source_hint') return null
    if (command === 'search_music') return (args as { provider: string }).provider === 'hitmos_fm' ? [source] : [fallback]
    if (command === 'match_discovery_candidates') return (args as { tracks: ExternalTrack[] }).tracks
    if (command === 'check_music_source') return true
    return null
  })
})

describe('profile source hints', () => {
  it('tries the MV query after a matching but unavailable SoundCloud recording', async () => {
    const artist = { ...track.artist, name: '9Lana' }
    const selected = { ...track, artist, title: 'BALALAIKA', duration_ms: 190000, album: { id: '52', title: 'BALALAIKA', artist, artwork: null } }
    const audio: ExternalTrack = { provider: 'soundcloud', external_id: '2362683368', title: 'BALALAIKA', channel: '9Lana', duration_ms: 190079 }
    const video: ExternalTrack = { provider: 'youtube', external_id: 'S2Xu6_XWy4M', title: '【MV】 「BALALAIKA」 / 9Lana', channel: '9Lana', duration_ms: 190000 }
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'search_music') {
        const { provider, query } = args as { provider: string; query: string }
        if (provider === 'soundcloud') return [audio]
        if (provider === 'youtube' && query === '9Lana "BALALAIKA" MV') return [video]
        return []
      }
      if (command === 'match_discovery_candidates') return (args as { tracks: ExternalTrack[] }).tracks
      return null
    })
    const accept = vi.fn(async (candidate: ExternalTrack) => candidate.provider === 'youtube')
    expect(await resolveDiscoveryTrack(selected, accept, () => true)).toBe(true)
    expect(accept.mock.calls.map(([candidate]) => candidate)).toEqual([audio, video])
    expect(invoke).toHaveBeenCalledWith('remember_discovery_source', expect.objectContaining({ track: video }))
  })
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
      provider: 'youtube', query: 'Song Example Game Original Soundtrack', expectedTitles: ['Song'],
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

  it('uses the entire verified Japanese title as an exact search phrase', async () => {
    const selected = { ...track, title: 'Normal -jingle-', duration_ms: 48000 }
    const aliases = [{ title: '通常 -jingle-', artist: track.artist.name }]
    const upload = { ...source, provider: 'youtube', external_id: 'VnQSyO0m_2Y', title: aliases[0]!.title, duration_ms: 48000 }
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'catalog_discovery') return { tracks: [{ ...selected, search_aliases: aliases }] }
      if (command === 'search_music') {
        return (args as { query: string }).query === '"通常 -jingle-" Artist' ? [upload] : []
      }
      if (command === 'match_discovery_candidates') return (args as { tracks: ExternalTrack[] }).tracks
      return null
    })
    const accept = vi.fn(async () => true)
    expect(await resolveDiscoveryTrack(selected, accept, () => true)).toBe(true)
    expect(accept).toHaveBeenCalledExactlyOnceWith(upload)
    expect(invoke).toHaveBeenCalledWith('search_music', { provider: 'youtube', query: '"通常 -jingle-" Artist', expectedTitles: ['Normal -jingle-', '通常 -jingle-'] })
  })

  it('verifies a complete official soundtrack before using localized titles or different artist credits', async () => {
    const album = { id: '52', title: 'Shin Megami Tensei: Devil Survivor Overclocked Original SoundTrack', artist: track.artist, artwork: null }
    const reference: DiscoveryTrack[] = [
      { ...track, id: '101', title: 'Reset', duration_ms: 182000, album },
      { ...track, id: '102', title: 'Normal -jingle-', duration_ms: 49000, album },
      { ...track, id: '103', title: 'Opening', duration_ms: 65000, album },
      { ...track, id: '104', title: 'Ending', duration_ms: 132000, album },
    ]
    const uploads: ExternalTrack[] = [
      { ...source, provider: 'youtube', external_id: '0kwzs0N2cAY', title: 'Reset', channel: 'Different official credit', duration_ms: 182000 },
      { ...source, provider: 'youtube', external_id: 'VnQSyO0m_2Y', title: '通常 -jingle-', channel: 'ATLUS GAME MUSIC - Topic', duration_ms: 48000 },
      { ...source, provider: 'youtube', external_id: 'abcdefghijk', title: 'Opening', duration_ms: 65000 },
      { ...source, provider: 'youtube', external_id: 'ABCDEFGHIJK', title: 'Ending', duration_ms: 132000 },
    ]
    const selected = reference[1]!
    expect(matchAlbumPosition(selected, reference, uploads)?.candidate).toEqual(uploads[1])
    expect(matchAlbumPosition(reference[0]!, reference, uploads)?.candidate).toEqual(uploads[0])
    expect(matchAlbumPosition(selected, reference, uploads.slice(1))).toBeUndefined()
    expect(matchAlbumPosition(selected, reference, [uploads[1]!, uploads[0]!, ...uploads.slice(2)])).toBeUndefined()
    expect(matchAlbumPosition(selected, reference, [uploads[0]!, { ...uploads[1]!, title: '通常 -jingle- (Remix)' }, ...uploads.slice(2)])).toBeUndefined()

    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'catalog_discovery') {
        return (args as { request: { scope: string } }).request.scope === 'release'
          ? { tracks: reference, albums: [album], partial: false, next_offset: null }
          : { tracks: [selected] }
      }
      if (command === 'search_music') return (args as { provider: string }).provider === 'youtube_music_album' ? uploads : []
      if (command === 'match_discovery_candidates') {
        const { candidate, tracks } = args as { candidate: { search_aliases?: { title: string }[] }; tracks: ExternalTrack[] }
        return tracks.filter(row => candidate.search_aliases?.some(alias => alias.title === row.title))
      }
      return null
    })
    const accept = vi.fn(async () => true)
    expect(await resolveDiscoveryTrack(selected, accept, () => true)).toBe(true)
    expect(accept).toHaveBeenCalledExactlyOnceWith(uploads[1])
  })

  it('aligns a localized album with one extra recording only when the alignment is unique', () => {
    const reference: DiscoveryTrack[] = Array.from({ length: 8 }, (_, index) => ({
      ...track, id: String(index + 1), title: `Track ${index}`, duration_ms: 40000 + index * 10000,
    }))
    reference[4] = { ...reference[4]!, title: 'Normal -jingle-' }
    const uploads: ExternalTrack[] = reference.map((row, index) => ({
      ...source, provider: 'youtube', external_id: String(index).padStart(11, '0'),
      title: index === 4 ? '通常 -jingle-' : row.title, duration_ms: row.duration_ms,
    }))
    const extra = { ...uploads[0]!, external_id: 'abcdefghijk', title: 'Bonus', duration_ms: 182000 }
    const expanded = [...uploads.slice(0, 2), extra, ...uploads.slice(2)]
    expect(matchAlbumPosition(reference[4]!, reference, expanded)?.candidate).toEqual(uploads[4])
    const ambiguous = [...uploads.slice(0, 2), { ...uploads[2]!, external_id: 'abcdefghijk' }, ...uploads.slice(2)]
    expect(matchAlbumPosition(reference[4]!, reference, ambiguous)).toBeUndefined()
    expect(matchAlbumPosition(reference[4]!, reference, [...expanded, { ...extra, external_id: 'ABCDEFGHIJK' }])).toBeUndefined()
  })

  it('tries the persisted source before doing any provider search', async () => {
    vi.mocked(invoke).mockResolvedValueOnce(source)
    const accept = vi.fn(async () => true)
    const searching = vi.fn()
    expect(await resolveDiscoveryTrack(track, accept, () => true, undefined, searching)).toBe(true)
    expect(accept).toHaveBeenCalledWith(source)
    expect(searching).not.toHaveBeenCalled()
    expect(invoke).not.toHaveBeenCalledWith('search_music', expect.anything())
    expect(invoke).toHaveBeenCalledWith('remember_discovery_source', { candidate: key, track: source })
  })

  it('falls back from a stale hint, without trying the same source twice', async () => {
    vi.mocked(invoke).mockResolvedValueOnce(source)
    const accept = vi.fn(async (candidate: ExternalTrack) => candidate.provider === 'soundcloud')
    const searching = vi.fn()
    expect(await resolveDiscoveryTrack(track, accept, () => true, undefined, searching)).toBe(true)
    expect(searching).toHaveBeenCalled()
    expect(accept.mock.calls.map(([candidate]) => candidate)).toEqual([source, fallback])
    expect(invoke).toHaveBeenCalledWith('remember_discovery_source', { candidate: key, track: fallback })
  })

  it('reports the difference between unmatched metadata and failed audio', async () => {
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'search_music') {
        return (args as { provider: string }).provider === 'youtube_music'
          ? [{ ...fallback, title: 'Different song' }]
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
      provider: 'youtube_music', candidates: 1, matched: 0, accepted: false,
    })
    expect(invoke).toHaveBeenCalledWith('report_music_resolution', {
      provider: 'soundcloud', candidates: 1, matched: 1, accepted: false,
    })
  })
})

it('does not repeat searches for case-only aliases and retains focused album queries', async () => {
  const selected: DiscoveryTrack = { ...track, title: 'не спать', artist: { ...track.artist, name: 'Aikko' },
    duration_ms: 143000, album: { id: 'release', title: 'грейвейв', artist: track.artist, artwork: null } }
  vi.mocked(invoke).mockReset()
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === 'search_music' || command === 'match_discovery_candidates') return []
    if (command === 'catalog_discovery' && (args as { request: { scope: string } }).request.scope === 'recording_aliases') {
      return { tracks: [{ ...selected, search_aliases: [{ artist: 'aikko', title: 'не спать', album: 'грейвейв' }] }] }
    }
    return null
  })
  expect(await resolveDiscoveryTrack(selected, async () => false, () => true)).toBe(false)
  const queries = vi.mocked(invoke).mock.calls.filter(([command]) => command === 'search_music')
    .map(([, args]) => args as { provider: string; query: string })
  expect(queries.filter(({ query }) => query.toLowerCase() === 'aikko не спать')).toHaveLength(3)
  expect(queries.some(({ provider }) => provider === 'hitmos_fm')).toBe(false)
  expect(queries).toContainEqual({ provider: 'youtube', query: 'Aikko "не спать" грейвейв', expectedTitles: ['не спать'] })
  expect(queries.filter(({ query }) => query === 'не спать грейвейв')).toHaveLength(1)
})

it('adds track context to searches and records outcomes only when diagnostics are enabled', async () => {
  const context = { title: track.title, artist: track.artist.name, duration_ms: track.duration_ms }
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === 'music_search_trace') return { enabled: true }
    if (command === 'discovery_source_hint') return null
    if (command === 'search_music') return [fallback]
    if (command === 'match_discovery_candidates') return (args as { tracks: ExternalTrack[] }).tracks
    return null
  })
  const accept = vi.fn(async () => true)
  expect(await resolveDiscoveryTrack(track, accept, () => true)).toBe(true)
  expect(invoke).toHaveBeenCalledWith('search_music', { provider: 'soundcloud', query: 'Artist Song', traceTrack: context, expectedTitles: ['Song'] })
  expect(accept).toHaveBeenCalledExactlyOnceWith(fallback, context)
  expect(invoke).toHaveBeenCalledWith('music_search_trace', {
    track: context, event: { stage: 'candidate_outcome', provider: fallback.provider, external_id: fallback.external_id, accepted: true, error_code: undefined },
  })
  expect(invoke).toHaveBeenCalledWith('music_search_trace', {
    track: context, event: { stage: 'finished', accepted: true, canceled: false },
  })
})

it('auditions ranked review candidates only after strict discovery fails, without saving a hint', async () => {
  const best: ExternalTrack = { ...source, provider: 'youtube', external_id: 'abcdefghijk', duration_ms: 192000 }
  const other: ExternalTrack = { ...best, external_id: 'ABCDEFGHIJK', duration_ms: 198000 }
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === 'search_music') {
      const { provider } = args as { provider: string }
      return provider === 'youtube_music' ? [other] : provider === 'youtube' ? [best] : []
    }
    if (command === 'match_discovery_candidates') {
      const { reviewOnly, tracks } = args as { reviewOnly?: boolean; tracks: ExternalTrack[] }
      return reviewOnly ? [...tracks].sort((a, b) => a.duration_ms! - b.duration_ms!) : []
    }
    return null
  })
  const exact = vi.fn(async () => false)
  const preview = vi.fn(async (candidate: ExternalTrack) => candidate.external_id === other.external_id)
  expect(await resolveDiscoveryTrack(track, exact, () => true, undefined, undefined, undefined, preview)).toBe(true)
  expect(exact).not.toHaveBeenCalled()
  expect(preview.mock.calls.map(([candidate]) => candidate)).toEqual([best, other])
  expect(invoke).not.toHaveBeenCalledWith('remember_discovery_source', expect.anything())
  // Download and prefetch callers have no audition callback.
  expect(await resolveDiscoveryTrack(track, exact, () => true)).toBe(false)
  expect(preview).toHaveBeenCalledTimes(2)
})
