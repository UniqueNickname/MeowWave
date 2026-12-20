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
  it('does not query turned-off sources or turn absence into a confirmation', async () => {
    calls.catalog.mockResolvedValue(empty())
    calls.providers.mockResolvedValue([])
    const outcome = await matchLocalAudio(row, [], context())
    expect(outcome).toEqual({ state: 'unknown', candidates: [] })
    expect(calls.source).not.toHaveBeenCalled()
    expect(JSON.stringify(calls.catalog.mock.calls)).not.toContain(row.file?.sha256)
    expect(JSON.stringify(calls.catalog.mock.calls)).not.toContain(row.name)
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
  it('leaves a timeout pending and retries on the next pass', async () => {
    calls.catalog.mockResolvedValue(empty())
    calls.providers.mockResolvedValue(['monochrome'])
    calls.source.mockRejectedValueOnce(new Error('timeout')).mockResolvedValue({ tracks: [] })
    const state = context()
    expect((await matchLocalAudio(row, [], state)).state).toBe('pending')
    expect((await matchLocalAudio(row, [], state)).state).toBe('unknown')
  })
})
