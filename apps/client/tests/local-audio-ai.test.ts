import type { ScanPage, ScanRow } from '../src/shared/platform'
import type { AudioCandidate, AudioMatch } from '../src/widgets/import-panel/model/localAudioMatching'
import { invoke } from '@tauri-apps/api/core'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { createLocalAudioAi, localAudioImportItem } from '../src/widgets/import-panel/model/localAudioAi'
import { saveAiDraft } from '../src/widgets/import-panel/model/localAudioAiDraft'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn(), isTauri: vi.fn(() => true) }))
vi.mock('../src/shared/platform/playbackPriority', () => ({ waitForForegroundPlayback: (current: () => boolean) => Promise.resolve(current()) }))

const canonical = 'b8b1ec13-df83-4ed4-9aab-f5bcd323a187'
const second = 'b8b1ec13-df83-4ed4-9aab-f5bcd323a188'
const row: ScanRow = {
  name: 'private-file.flac', file: { bytes: 42, sha256: 'a'.repeat(64) }, modified_ms: 42,
  tags: { title: 'Tune', album: 'Album', artists: ['Artist'], duration_ms: 125000,
    album_artists: [], composers: [], disc: 1, track: 1, mbid: null, isrc: null, cover: null },
  sidecars: [], issues: [],
}
const page: ScanPage = { kind: 'page', items: [row, { ...row, tags: { ...row.tags!, title: 'Second' } }], total: 2, offset: 0, end: 'completed' }
const recording = (id: string, title: string) => ({ id, title, duration_ms: 125000, artists: [{ name: 'Artist' }], version_kind: 'original', metadata: { album_title: 'Album' } })
const remote = (title: string, album = 'Album', duration = 125000) => ({
  id: title === 'Tune' ? 'mc-t-1' : 'mc-t-2', title, artists: ['Artist'], album, duration_ms: duration, source: 'monochrome',
})

beforeEach(() => vi.mocked(invoke).mockReset())
describe('local audio discography assistant', () => {
  it('creates a metadata-only preview and reuses artist analysis for the entire page', async () => {
    const analyzed: string[] = []
    vi.mocked(invoke).mockImplementation(async (cmd, args) => {
      if (cmd === 'import_preview') return { preview: { id: 'preview' } }
      if (cmd === 'import_yandex_analyze') {
        const request = (args as { input: { artist: string; track?: { title: string } } }).input
        if (!request.track) { analyzed.push(request.artist); return { done: true } }
        return { choice: remote(request.track.title) }
      }
      if (cmd === 'import_metadata_lookup') return { providers: ['monochrome'] }
      if (cmd === 'discovery_track_states') return { 'mc-t-1': { kind: 'known', recording: recording(canonical, 'Tune') }, 'mc-t-2': { kind: 'known', recording: recording(second, 'Second') } }
      return null
    })
    const lookup = createLocalAudioAi(new AbortController().signal, () => {}).page(page)
    expect(await lookup(row, 0)).toMatchObject({ state: 'unique', candidates: [{ id: canonical, evidence: 'discography' }] })
    expect(await lookup(page.items[1]!, 1)).toMatchObject({ state: 'unique', candidates: [{ id: second }] })
    expect(analyzed).toEqual(['Artist'])
    const preview = vi.mocked(invoke).mock.calls.find(([cmd]) => cmd === 'import_preview')
    expect(preview).toEqual(['import_preview', { input: { source: 'local_files', items: [localAudioImportItem(row, 0), localAudioImportItem(page.items[1]!, 1)] } }])
    const serialized = JSON.stringify(vi.mocked(invoke).mock.calls)
    expect(serialized).not.toContain(row.name)
    expect(serialized).not.toContain(row.file!.sha256)
    expect(vi.mocked(invoke).mock.calls.some(([cmd]) => cmd === 'import_confirm')).toBe(false)
  })

  it.each([remote('Tune', 'Wrong album'), remote('Tune', 'Album', 150000), remote('Tune (Live)')])('rejects incompatible tagged audio before publishing', async (choice) => {
    vi.mocked(invoke).mockImplementation(async (cmd, args) => {
      if (cmd === 'import_preview') return { preview: { id: 'preview' } }
      if (cmd === 'import_yandex_analyze') return (args as { input: { track?: unknown } }).input.track ? { choice } : { done: true }
      return null
    })
    expect(await createLocalAudioAi(new AbortController().signal, () => {}).page(page)(row, 0)).toBeUndefined()
    expect(vi.mocked(invoke).mock.calls.some(([cmd]) => cmd === 'discovery_import_recording')).toBe(false)
  })

  it('recovers an exact tagged release from the highest-priority provider without accepting a lower-priority duplicate', async () => {
    const edition = { id: 'mc-a-1', title: 'Album', artist: 'Artist' }
    const choice = (id: string, provider: string): AudioCandidate => ({
      id, provider, kind: 'discovery', title: 'Tune', artists: ['Artist'], album: 'Album',
      duration: 125000, evidence: 'provider', edition,
    })
    vi.mocked(invoke).mockImplementation(async (cmd) => {
      if (cmd === 'import_metadata_lookup') return { providers: ['monochrome', 'deezer'] }
      if (cmd === 'discovery_track_states') return { 'mc-t-1': { kind: 'known', recording: recording(canonical, 'Tune') } }
      return null
    })
    const ai = createLocalAudioAi(new AbortController().signal, () => {})
    expect(await ai.confirmFallback(row, [choice('123', 'deezer'), choice('mc-t-1', 'monochrome')])).toMatchObject({
      state: 'unique', candidates: [{ id: canonical, evidence: 'discography' }],
    })
    expect(await ai.confirmFallback(row, [choice('mc-t-1', 'monochrome'), choice('mc-t-3', 'monochrome')])).toBeUndefined()
    expect(await ai.confirmFallback(row, [{ ...choice('mc-t-1', 'monochrome'), album: 'Wrong album' }])).toBeUndefined()
    expect(await ai.confirmFallback(row, [{ ...choice('mc-t-1', 'monochrome'), title: 'Tune (Live)' }])).toBeUndefined()
    expect(await ai.confirmFallback(row, [choice('ne-t-1', 'netease')])).toBeUndefined()
  })

  it('selects solo and featured versions of a repeated title as distinct provider and canonical IDs', async () => {
    const edition = { id: 'mc-a-1', title: 'Album', artist: 'Artist' }
    const solo: AudioCandidate = { id: 'mc-t-1', provider: 'monochrome', kind: 'discovery', title: 'Tune', artists: ['Artist'], album: 'Album', duration: 125000, evidence: 'provider', edition }
    const guest: AudioCandidate = { ...solo, id: 'mc-t-2', artists: ['Artist', 'Guest'] }
    vi.mocked(invoke).mockImplementation(async cmd => {
      if (cmd === 'import_metadata_lookup') return { providers: ['monochrome'] }
      if (cmd === 'discovery_track_states') return {
        'mc-t-1': { kind: 'known', recording: recording(canonical, 'Tune') },
        'mc-t-2': { kind: 'known', recording: { ...recording(second, 'Tune'), artists: [{ name: 'Artist' }, { name: 'Guest' }] } },
      }
      return null
    })
    const ai = createLocalAudioAi(new AbortController().signal, () => {})
    expect(await ai.confirmFallback(row, [solo, guest])).toMatchObject({ candidates: [{ id: canonical }] })
    const tagged = { ...row, tags: { ...row.tags!, title: 'Tune (feat. Guest)' } }
    expect(await ai.confirmFallback(tagged, [solo, guest])).toMatchObject({ candidates: [{ id: second }] })
    expect(await ai.confirmFallback(tagged, [solo])).toBeUndefined()
  })

  it('keeps all credited artists through a verified localized canonical redirect', async () => {
    const tagged = { ...row, tags: { ...row.tags!, artists: ['Artist', 'Guest'] } }
    const taggedPage = { ...page, items: [tagged], total: 1 }
    const choice = { ...remote('Tune'), artists: ['Artist', 'Guest'] }
    let aliases = ['Artist']
    vi.mocked(invoke).mockImplementation(async (cmd, args) => {
      if (cmd === 'import_preview') return { preview: { id: 'preview' } }
      if (cmd === 'import_yandex_analyze') return (args as { input: { track?: unknown } }).input.track ? { choice } : { done: true }
      if (cmd === 'import_metadata_lookup') return { providers: ['monochrome'] }
      if (cmd === 'discovery_track_states') return { 'mc-t-1': { kind: 'known', recording: { ...recording(canonical, 'Tune'), artists: [{ name: '日本語', alias_names: aliases }, { name: 'Guest' }] } } }
      return null
    })
    expect(await createLocalAudioAi(new AbortController().signal, () => {}).page(taggedPage)(tagged, 0)).toMatchObject({ state: 'unique', candidates: [{ id: canonical }] })
    aliases = []
    expect(await createLocalAudioAi(new AbortController().signal, () => {}).page(taggedPage)(tagged, 0)).toBeUndefined()
  })

  it('refreshes only the exact cached recording when canonical credit names are stale', async () => {
    const tagged = { ...row, tags: { ...row.tags!, artists: ['Artist', 'Guest'] } }
    const taggedPage = { ...page, items: [tagged], total: 1 }
    const choice = { ...remote('Tune'), artists: ['Artist', 'Guest'] }
    let refreshed = { ...recording(canonical, 'Tune'), artists: [{ name: 'Artist' }, { name: 'Guest' }] }
    let cached = false
    vi.mocked(invoke).mockImplementation(async (cmd, args) => {
      if (cmd === 'import_preview') return { preview: { id: 'preview' } }
      if (cmd === 'import_yandex_analyze') return (args as { input: { track?: unknown } }).input.track ? { choice } : { done: true }
      if (cmd === 'import_metadata_lookup') return { providers: ['monochrome'] }
      if (cmd === 'discovery_track_states') return { 'mc-t-1': { kind: 'known', recording: { ...recording(canonical, 'Tune'), artists: [{ name: '日本語' }, { name: 'Guest' }] } } }
      if (cmd === 'catalog_page') return { items: [{ kind: 'recording', recording: refreshed }], cached, next_cursor: null }
      return null
    })
    const match = () => createLocalAudioAi(new AbortController().signal, () => {}).page(taggedPage)(tagged, 0)
    expect(await match()).toMatchObject({ state: 'unique', candidates: [{ id: canonical, artists: ['Artist', 'Guest'] }] })
    expect(vi.mocked(invoke).mock.calls.find(([cmd]) => cmd === 'catalog_page')?.[1]).toMatchObject({ view: { query: canonical, filter: 'recording' } })
    cached = true
    expect(await match()).toBeUndefined()
    cached = false
    refreshed = { ...refreshed, id: second }
    expect(await match()).toBeUndefined()
    refreshed = { ...refreshed, id: canonical, artists: [{ name: 'Artist' }] }
    expect(await match()).toBeUndefined()
  })

  it('reuses one strict catalog recording before creating another provider edition', async () => {
    const edition = { id: 'mc-a-1', title: 'Album', artist: 'Artist' }
    const provider: AudioCandidate = { id: 'mc-t-1', provider: 'monochrome', kind: 'discovery', title: 'Tune', artists: ['Artist'], album: 'Album', duration: 125000, evidence: 'provider', edition }
    const existing: AudioCandidate = { ...provider, id: canonical, kind: 'canonical', evidence: 'catalog', provider: undefined, edition: { id: second, title: 'Album' } }
    vi.mocked(invoke).mockImplementation(async cmd => cmd === 'import_metadata_lookup' ? { providers: ['monochrome'] } : null)
    const ai = createLocalAudioAi(new AbortController().signal, () => {})
    expect(await ai.confirmFallback(row, [provider, existing])).toMatchObject({ state: 'unique', candidates: [{ id: canonical }] })
    expect(await ai.confirmFallback(row, [provider, existing, { ...existing, id: second }])).toBeUndefined()
    expect(vi.mocked(invoke).mock.calls.some(([cmd]) => cmd === 'discovery_import_recording')).toBe(false)
  })

  it('prefers the strict saved equivalent edition and never publishes an unverified sibling', async () => {
    const equivalence = 'verified-group'
    const edition = { id: 'mc-a-1', title: 'Album', artist: 'Artist', equivalence, preferredSavedIds: ['550065052'] }
    const provider: AudioCandidate = { id: 'mc-t-1', provider: 'monochrome', kind: 'discovery', title: 'Tune', artists: ['Artist'], album: 'Album', duration: 125000, evidence: 'provider', edition }
    const saved: AudioCandidate = { ...provider, id: '101', provider: 'deezer', edition: { ...edition, id: '550065052' } }
    vi.mocked(invoke).mockImplementation(async cmd => {
      if (cmd === 'import_metadata_lookup') return { providers: ['monochrome', 'deezer'] }
      if (cmd === 'discovery_track_states') return { '101': { kind: 'known', recording: recording(canonical, 'Tune') } }
      return null
    })
    const ai = createLocalAudioAi(new AbortController().signal, () => {})
    expect(await ai.confirmFallback(row, [provider, saved])).toMatchObject({ state: 'unique', candidates: [{ id: canonical, provider: 'deezer' }] })
    expect(await ai.confirmFallback(row, [provider])).toBeUndefined()
    expect(await ai.confirmFallback(row, [provider, { ...saved, artists: ['Other'] }])).toBeUndefined()
    expect(vi.mocked(invoke).mock.calls.some(([cmd]) => cmd === 'discovery_import_recording')).toBe(false)
  })

  it('hydrates complete credits of the exact saved Deezer track before choosing an edition', async () => {
    const tagged = { ...row, tags: { ...row.tags!, artists: ['Artist', 'Guest'] } }
    const edition = { id: '550065052', title: 'Album', artist: 'Artist', equivalence: 'proven', preferredSavedIds: ['550065052'] }
    const saved: AudioCandidate = { id: '101', provider: 'deezer', kind: 'discovery', title: 'Tune', artists: ['Artist'], album: 'Album', duration: 125000, evidence: 'provider', edition }
    const sibling: AudioCandidate = { ...saved, id: 'mc-t-1', provider: 'monochrome', artists: ['Artist', 'Guest'], edition: { ...edition, id: 'mc-a-1' } }
    const artist = { id: '1', name: 'Artist' }
    const guest = { id: '2', name: 'Guest' }
    let track = { id: '101', title: 'Tune', duration_ms: 125000, artist, contributors: [artist, guest], album: { id: edition.id, title: 'Album' } }
    let partial = false
    vi.mocked(invoke).mockImplementation(async cmd => {
      if (cmd === 'import_metadata_lookup') return { providers: ['monochrome', 'deezer'] }
      if (cmd === 'catalog_discovery') return { artists: [artist, guest], tracks: [track], albums: [track.album], partial, next_offset: null }
      if (cmd === 'discovery_track_states') return { '101': { kind: 'known', recording: { ...recording(canonical, 'Tune'), artists: [artist, guest] } } }
      return null
    })
    const ai = createLocalAudioAi(new AbortController().signal, () => {})
    expect(await ai.confirmFallback(tagged, [sibling, saved])).toMatchObject({ state: 'unique', candidates: [{ id: canonical, provider: 'deezer' }] })
    expect(await ai.confirmFallback(tagged, [sibling, saved])).toMatchObject({ state: 'unique' })
    expect(vi.mocked(invoke).mock.calls.filter(([cmd]) => cmd === 'catalog_discovery')).toHaveLength(1)
    const match = () => createLocalAudioAi(new AbortController().signal, () => {}).confirmFallback(tagged, [sibling, saved])
    partial = true
    expect(await match()).toBeUndefined()
    partial = false
    track = { ...track, album: { ...track.album, id: 'wrong-album' } }
    expect(await match()).toBeUndefined()
    track = { ...track, album: { ...track.album, id: edition.id }, contributors: [artist] }
    expect(await match()).toBeUndefined()
    track = { ...track, contributors: [artist, guest], id: 'other-track' }
    expect(await match()).toBeUndefined()
  })

  it('keeps a verified canonical source link even when the saved album display name has been merged', async () => {
    vi.mocked(invoke).mockImplementation(async (cmd, args) => {
      if (cmd === 'import_preview') return { preview: { id: 'preview' } }
      if (cmd === 'import_yandex_analyze') return (args as { input: { track?: unknown } }).input.track ? { choice: remote('Tune') } : { done: true }
      if (cmd === 'import_metadata_lookup') return { providers: ['monochrome'] }
      if (cmd === 'discovery_track_states') return { 'mc-t-1': { kind: 'known', recording: { ...recording(canonical, 'Tune'), metadata: { album_title: 'Album — localized' } } } }
      return null
    })
    expect(await createLocalAudioAi(new AbortController().signal, () => {}).page(page)(row, 0)).toMatchObject({
      state: 'unique', candidates: [{ id: canonical }],
    })
  })

  it('persists only untouched, nonduplicate AI choices without confirming or copying files', async () => {
    vi.mocked(invoke).mockImplementation(async (cmd, args) => {
      if (cmd !== 'local_audio_scan') return null
      if ((args as { request: { operation: string } }).request.operation === 'review') return {
        kind: 'review', draft: { revision: 4, confirmed: null, decisions: { 1: { excluded: true, choice: null } } }, rows: ['ready', 'ready', 'ready'],
      }
      return { kind: 'review' }
    })
    const match = (id: string): AudioMatch => ({ state: 'unique', candidates: [{ id, kind: 'canonical', title: 'Tune', artists: ['Artist'], duration: 125000, evidence: 'discography' }] })
    await saveAiDraft('scan', [{ index: 0, match: match(canonical) }, { index: 1, match: match(second) }, { index: 2, match: match(second) }], () => true)
    expect(vi.mocked(invoke).mock.calls[1]).toMatchObject(['local_audio_scan', { request: { operation: 'review_edit', id: 'scan', revision: 4,
      edit: { kind: 'accept', choices: [{ index: 0 }, { index: 2 }] } } }])
    expect(vi.mocked(invoke).mock.calls).toHaveLength(2)
  })
})
