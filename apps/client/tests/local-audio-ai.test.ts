import type { ScanPage, ScanRow } from '../src/shared/platform'
import type { AudioMatch } from '../src/widgets/import-panel/model/localAudioMatching'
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
