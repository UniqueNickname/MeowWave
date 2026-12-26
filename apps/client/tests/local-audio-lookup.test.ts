import type { ScanRow } from '../src/shared/platform'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { matchLocalAudio } from '../src/widgets/import-panel/model/localAudioLookup'

const calls = vi.hoisted(() => ({
  catalog: vi.fn(), providers: vi.fn(), source: vi.fn(),
}))
vi.mock('../src/shared/platform', () => ({
  readCatalogSearchPage: calls.catalog,
  importMetadataPlan: calls.providers,
  queryImportMetadata: calls.source,
}))
vi.mock('../src/shared/platform/playbackPriority', () => ({ waitForForegroundPlayback: (current: () => boolean) => Promise.resolve(current()) }))

const row: ScanRow = {
  name: 'private-filename.flac', file: { bytes: 42, sha256: 'a'.repeat(64) }, modified_ms: 1,
  tags: { title: 'Tokyo song', artists: ['東京'], album: 'Album', duration_ms: 180_000,
    album_artists: [], composers: [], disc: 1, track: 1, mbid: 'b8b1ec13-df83-4ed4-9aab-f5bcd323a187', isrc: null, cover: null },
  sidecars: [], issues: [],
}
const empty = () => ({ items: [], next_cursor: null, cached: false })
function context() {
  return { signal: new AbortController().signal, borrowExternal: () => true, cache: new Map(), cooldowns: new Map() }
}

afterEach(() => vi.resetAllMocks())

describe('local file metadata lookup', () => {
  it('asks the exact local/catalog lookup before external metadata', async () => {
    calls.catalog.mockResolvedValue({
      ...empty(),
      items: [{ kind: 'recording', recording: { id: 'canon', title: 'Tokyo song', duration_ms: 180_000, artists: [{ name: '東京' }] } }],
    })
    const outcome = await matchLocalAudio(row, [], context())
    expect(outcome.state).toBe('unique')
    expect(calls.catalog).toHaveBeenCalledWith({ kind: 'search', filter: 'recording', query: `mbid:${row.tags!.mbid}` }, null, false, expect.any(AbortSignal))
    expect(calls.catalog).toHaveBeenCalledTimes(1)
    expect(calls.providers).not.toHaveBeenCalled()
  })
  it('refreshes an exact digest credit conflict without trusting the digest over mismatched tags', async () => {
    const id = 'b8b1ec13-df83-4ed4-9aab-f5bcd323a188'
    const digest = { id, kind: 'canonical' as const, evidence: 'digest' as const,
      title: 'Tokyo song', artists: ['Tokyo'], album: 'Album', duration: 180_000 }
    calls.catalog.mockResolvedValue({ ...empty(), items: [{ kind: 'recording', recording: {
      id, title: digest.title, duration_ms: digest.duration, artists: [{ name: 'Tokyo', alias_names: ['東京'] }],
    } }] })
    expect(await matchLocalAudio(row, [digest], context())).toMatchObject({ state: 'duplicate' })
    expect(calls.catalog).toHaveBeenCalledWith({ kind: 'search', filter: 'recording', query: id }, null, false, expect.any(AbortSignal))
    calls.catalog.mockClear()
    expect(await matchLocalAudio(row, [{ ...digest, title: 'Wrong song' }], context())).toMatchObject({ state: 'conflict' })
    expect(calls.catalog).not.toHaveBeenCalled()
    calls.catalog.mockResolvedValue({ ...empty(), items: [{ kind: 'recording', recording: {
      id: 'unrelated-recording', title: digest.title, duration_ms: digest.duration, artists: [{ name: 'Tokyo', alias_names: ['東京'] }],
    } }] })
    expect(await matchLocalAudio(row, [digest], context())).toMatchObject({ state: 'conflict' })
    calls.catalog.mockResolvedValue({ ...empty(), items: [{ kind: 'recording', recording: {
      id, title: digest.title, duration_ms: digest.duration, artists: [],
    } }] })
    expect(await matchLocalAudio(row, [digest], context())).toMatchObject({ state: 'conflict' })
  })

  it('checks a verified saved edition before AI can publish a duplicate', async () => {
    const tagged = { ...row, tags: { ...row.tags!, mbid: null } }
    const candidate = { id: 'mc-t-9', kind: 'discovery' as const, evidence: 'provider' as const, provider: 'monochrome',
      title: 'Tokyo song', artists: ['東京'], duration: 180_000, album: 'Album',
      edition: { id: 'mc-a-1', title: 'Album', artist: '東京', equivalence: 'proven', preferredSavedIds: ['550065052'] } }
    const ai = vi.fn()
    const confirmFallback = vi.fn().mockResolvedValue(undefined)
    const albums = new Map([['album', Promise.resolve({ tracks: [candidate], incomplete: true })]])
    expect(await matchLocalAudio(tagged, [], { ...context(), albums, ai, confirmFallback })).toMatchObject({ state: 'ambiguous', candidates: [{ id: candidate.id }] })
    expect(confirmFallback).toHaveBeenCalledExactlyOnceWith(tagged, [candidate])
    expect(ai).not.toHaveBeenCalled()
  })

  it('defers a missing track in an unavailable verified saved edition instead of publishing a sibling', async () => {
    const tagged = { ...row, tags: { ...row.tags!, mbid: null } }
    const ai = vi.fn()
    const albums = new Map([['album', Promise.resolve({ tracks: [], incomplete: true, protectedSavedEdition: true })]])
    expect(await matchLocalAudio(tagged, [], { ...context(), albums, ai })).toEqual({ state: 'pending', candidates: [], issue: 'sources' })
    expect(ai).not.toHaveBeenCalled()
  })

  it('does not query turned-off sources or turn absence into a confirmation', async () => {
    calls.catalog.mockResolvedValue(empty())
    calls.providers.mockResolvedValue([])
    const outcome = await matchLocalAudio(row, [], context())
    expect(outcome).toEqual({ state: 'unknown', candidates: [] })
    expect(calls.source).not.toHaveBeenCalled()
    expect(JSON.stringify(calls.catalog.mock.calls)).not.toContain(row.file?.sha256)
    expect(JSON.stringify(calls.catalog.mock.calls)).not.toContain(row.name)
  })
  it('queries a real individual credit and requires every separately tagged collaborator', async () => {
    calls.catalog.mockResolvedValue(empty())
    calls.providers.mockResolvedValue(['monochrome'])
    const tagged = { ...row, tags: { ...row.tags!, mbid: null, artists: ['東京; Guest'] } }
    const track = { id: 'mc-t-5', title: 'Tokyo song', artist: { name: '東京' }, duration_ms: 180_000 }
    calls.source.mockResolvedValue({ tracks: [{ ...track, contributors: [{ name: 'Guest' }] }] })
    expect(await matchLocalAudio(tagged, [], context())).toMatchObject({ state: 'ambiguous', candidates: [{ id: track.id }] })
    expect(calls.source).toHaveBeenCalledWith('monochrome', 'Tokyo song', '東京')
    calls.source.mockResolvedValue({ tracks: [track] })
    expect(await matchLocalAudio(tagged, [], context())).toMatchObject({ state: 'unknown' })
  })

  it('continues past a rate-limited source and never treats partial metadata as identity', async () => {
    calls.catalog.mockResolvedValue(empty())
    calls.providers.mockResolvedValue(['deezer', 'monochrome'])
    calls.source.mockImplementation((source) => {
      if (source === 'deezer') return Promise.reject(Object.assign(new Error('Rate limited'), { retry_after_seconds: 120 }))
      return Promise.resolve({ tracks: [{ id: 'mc-t-5', title: 'Tokyo song', artist: { name: '東京' }, duration_ms: 180_000 }] })
    })
    const state = context()
    const result = await matchLocalAudio(row, [], state)
    expect(result.state).toBe('ambiguous')
    expect(result.candidates[0]?.provider).toBe('monochrome')
    expect(calls.source.mock.calls).toEqual([['deezer', 'Tokyo song', '東京'], ['monochrome', 'Tokyo song', '東京']])
    expect(state.cooldowns.get('deezer')).toBeGreaterThan(Date.now())
    calls.source.mockClear()
    await matchLocalAudio(row, [], state)
    expect(calls.source.mock.calls).toEqual([['monochrome', 'Tokyo song', '東京']])
  })
  it('does not require a retry just because the local library cache has more results', async () => {
    calls.catalog.mockImplementation((_query, _cursor, localOnly) => Promise.resolve(localOnly
      ? { ...empty(), cached: true, next_cursor: 'cache:2' }
      : empty()))
    calls.providers.mockResolvedValue([])
    expect(await matchLocalAudio(row, [], context())).toEqual({ state: 'unknown', candidates: [] })
    expect(calls.catalog.mock.calls.filter(call => call[2])).toHaveLength(1)
  })

  it('checks the next catalog page before deciding a tagged track is absent', async () => {
    calls.catalog.mockImplementation((query, cursor, localOnly) => Promise.resolve(
      !localOnly && query.query === 'Tokyo song' && !cursor
        ? { ...empty(), next_cursor: 'second' }
        : cursor === 'second'
          ? { ...empty(), items: [{ kind: 'recording', recording: {
              id: 'canonical', title: 'Tokyo song', duration_ms: 180_000, artists: [{ name: '東京' }],
            } }] }
          : empty(),
    ))
    const result = await matchLocalAudio(row, [], context())
    expect(result.state).toBe('ambiguous')
    expect(result.candidates[0]?.id).toBe('canonical')
    expect(calls.providers).not.toHaveBeenCalled()
  })

  it('surfaces a soundtrack with abbreviated credits for manual review only', async () => {
    const tagged = { ...row, tags: { ...row.tags!, mbid: null, artists: ['東京, Orchestra and Choir'] } }
    calls.catalog.mockResolvedValue({
      ...empty(),
      items: [
        { kind: 'recording', recording: { id: 'same-album', title: 'Tokyo song', duration_ms: 180_000,
          metadata: { album_title: 'Album' }, artists: [{ name: '東京' }] } },
        { kind: 'recording', recording: { id: 'other-album', title: 'Tokyo song', duration_ms: 180_000,
          metadata: { album_title: 'Another Album' }, artists: [{ name: '東京' }] } },
        { kind: 'recording', recording: { id: 'wrong-version', title: 'Tokyo song', duration_ms: 180_000,
          metadata: { album_title: 'Album' }, artists: [{ name: '東京' }], version_kind: 'live' } },
      ],
    })
    const result = await matchLocalAudio(tagged, [], context())
    expect(result.state).toBe('ambiguous')
    expect(result.candidates.map(candidate => candidate.id)).toEqual(['same-album'])
    expect(calls.providers).not.toHaveBeenCalled()
  })

  it('retains an empty answer from a working source and marks only the search coverage incomplete', async () => {
    calls.catalog.mockResolvedValue(empty())
    calls.providers.mockResolvedValue(['deezer', 'monochrome'])
    calls.source.mockImplementation((source) => {
      if (source === 'deezer') throw new Error('Provider unavailable')
      return Promise.resolve({ tracks: [] })
    })
    expect(await matchLocalAudio(row, [], context())).toEqual({ state: 'unknown', issue: 'sources', candidates: [] })
    expect(calls.source.mock.calls.map(([provider]) => provider)).toEqual(['deezer', 'monochrome'])
  })

  it('does not turn two incomplete responses into a searched-without-match result', async () => {
    calls.catalog.mockResolvedValue(empty())
    calls.providers.mockResolvedValue(['deezer', 'monochrome'])
    calls.source.mockResolvedValueOnce({ tracks: [], partial: true }).mockRejectedValueOnce(new Error('Timeout'))
    expect(await matchLocalAudio(row, [], context())).toEqual({ state: 'pending', issue: 'sources', candidates: [] })
    expect(calls.source.mock.calls.map(([provider]) => provider)).toEqual(['deezer', 'monochrome'])
  })

  it('leaves a timeout pending and retries on the next pass', async () => {
    calls.catalog.mockResolvedValue(empty())
    calls.providers.mockResolvedValue(['monochrome'])
    calls.source.mockRejectedValueOnce(new Error('timeout')).mockResolvedValue({ tracks: [] })
    const state = context()
    expect(await matchLocalAudio(row, [], state)).toEqual({ state: 'pending', issue: 'sources', candidates: [] })
    expect((await matchLocalAudio(row, [], state)).state).toBe('unknown')
  })
})
