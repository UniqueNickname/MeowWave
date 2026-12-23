import { invoke } from '@tauri-apps/api/core'
import { expect, it, vi } from 'vitest'
import { createImportJobs } from '../src/widgets/import-panel/model/importJobs'
import { compatiblePlaylistRecording } from '../src/widgets/import-panel/model/missingLookup'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn(), isTauri: vi.fn(() => true) }))

const ref = 'spotify:track:AAAAAAAAAAAAAAAAAAAAAA'

it.each([
  ['ひかり - Hikari', 'ひかり - Hikari - (OP Theme to Fixture Season 2)'],
  ['Ｗ●ＲＫ', 'W• R K'],
  ['堕天 - Daten', '堕天'],
])('imports a Spotify primary-artist export through metadata lookup: %s', async (title, published) => {
  const item = { line_id: 'line', title, artists: ['Fixture'], provider_ref: ref }
  const track = { id: 'mc-t-42', title: published, artist: { id: 'artist', name: 'Fixture' }, contributors: [{ id: 'guest', name: 'Guest' }], album: { title: published, release_type: 'single' }, duration_ms: 180000 }
  const imported: { line_id: string; recording_id: string }[] = []
  vi.mocked(invoke).mockReset()
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === 'import_preview') return { preview: { id: 'preview', items: [{ line_id: 'line', state: 'unmatched', payload: item }] } }
    if (command === 'import_yandex_analyze') return { done: true, artists_total: 1, choice: null }
    if (command === 'import_metadata_lookup') return { providers: ['monochrome'], tracks: [track] }
    if (command === 'discovery_import_recording') return { id: 'recording' }
    if (command === 'import_confirm') {
      const input = (args as { input: { retry_yandex?: boolean; resolutions: typeof imported } }).input
      if (input.retry_yandex) imported.push(...input.resolutions)
      return { preview_id: 'preview', playlist: { id: 'playlist' }, imported: [...imported], unresolved: [], skipped: [] }
    }
    return null
  })
  const manager = createImportJobs()
  manager.start({ source: 'json', items: [item], sourceAlbums: { line: title }, initialTitle: 'Fixture' }, 'Fixture', false, true)
  await vi.waitFor(() => expect(manager.jobs.value[0]?.phase).toBe('completed'))
  expect(manager.jobs.value[0]?.result?.imported).toEqual([{ line_id: 'line', recording_id: 'recording' }])
})

it('does not relax title, version, album or complete-credit validation outside the Spotify primary-artist export', () => {
  const item = { line_id: 'line', title: 'Tune', artists: ['Fixture'], provider_ref: ref }
  const check = (candidateTitle: string, artists: string[], album: string, input = item, auto: ReadonlySet<string> | undefined = new Set()) =>
    compatiblePlaylistRecording(input, candidateTitle, artists, 125000, album, 'Tune', auto)
  expect(check('Tune', ['Fixture', 'Guest'], 'Tune')).toBe(true)
  expect(check('Tune (Live)', ['Fixture', 'Guest'], 'Tune')).toBe(false)
  expect(check('Tune', ['Fixture', 'Guest'], 'Different album')).toBe(false)
  expect(check('Tune', ['Unrelated'], 'Tune')).toBe(false)
  expect(check('Tune', ['Fixture', 'Guest'], 'Tune', { ...item, provider_ref: '' })).toBe(false)
  expect(compatiblePlaylistRecording(item, 'Tune', ['Fixture', 'Guest'], 125000, 'Tune', 'Tune')).toBe(false)
})
