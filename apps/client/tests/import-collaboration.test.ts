import { invoke } from '@tauri-apps/api/core'
import { expect, it, vi } from 'vitest'
import { createImportJobs } from '../src/widgets/import-panel/model/importJobs'
import { compatiblePlaylistRecording } from '../src/widgets/import-panel/model/missingLookup'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn(), isTauri: vi.fn(() => true) }))

it.each([true, false])('imports a three-artist JSON collaboration when only the third artist has a profile (indexed=%s)', async (indexed) => {
  const item = { line_id: 'line', title: 'Tune', artists: ['Unknown A', 'Unknown B', 'Artist'] }
  const queryArtists: string[] = []
  const imported: { line_id: string; recording_id: string }[] = []
  vi.mocked(invoke).mockReset()
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === 'import_preview') return { preview: { id: 'preview', items: [{ line_id: 'line', state: 'unmatched', payload: item }] } }
    if (command === 'import_yandex_analyze') {
      const input = (args as { input: { artist: string; track?: { title: string } } }).input
      if (!input.track) return { done: true, artists_total: input.artist === 'Artist' ? 1 : 0 }
      return { choice: indexed && input.artist === 'Artist' ? { id: 'mc-t-42', title: 'Tune', artists: ['Artist'], album: 'Album', duration_ms: 125000, release_type: 'album' } : null }
    }
    if (command === 'import_metadata_lookup') {
      if (!args || !('title' in args)) return { providers: ['monochrome'], ai_enabled: true }
      queryArtists.push(String(args.artist))
      return { tracks: [{ id: 'mc-t-42', title: 'Tune', artist: { id: 'artist', name: 'Artist' }, album: { title: 'Album', release_type: 'album' }, duration_ms: 125000 }] }
    }
    if (command === 'discovery_import_recording') return { id: 'recording' }
    if (command === 'import_confirm') {
      const input = (args as { input: { retry_yandex?: boolean; resolutions: typeof imported } }).input
      if (input.retry_yandex) imported.push(...input.resolutions)
      return { preview_id: 'preview', playlist: { id: 'playlist' }, imported: [...imported], unresolved: [], skipped: [] }
    }
    return null
  })
  const manager = createImportJobs()
  manager.start({ source: 'json', items: [item], sourceAlbums: { line: 'Album' }, initialTitle: 'Fixture' }, 'Fixture', false, true)
  await vi.waitFor(() => expect(manager.jobs.value[0]?.phase).toBe('completed'))
  const job = manager.jobs.value[0]!
  expect(job.yandexArtistPages).toEqual({ 'unknown a': false, 'unknown b': false, artist: true })
  expect(job.result?.imported).toEqual([{ line_id: 'line', recording_id: 'recording' }])
  expect(queryArtists).toEqual(indexed ? [] : ['Artist'])
  expect(job.diagnostics?.lines.line).toContainEqual(expect.objectContaining({ code: 'ARTIST_NO_PAGE' }))
  if (indexed) expect(job.diagnostics?.lines.line).toContainEqual(expect.objectContaining({ code: 'INDEX_PARTIAL_CREDITS' }))
})

it('does not equate a different collaboration, live edition or unverified credit to the target', () => {
  const item = { line_id: 'line', title: 'Tune', artists: ['Unknown A', 'Artist', 'Unknown B'] }
  const absent = new Set(['unknown a', 'unknown b'])
  expect(compatiblePlaylistRecording(item, 'Tune', ['Artist'], 125000, 'Album', 'Album', absent)).toBe(true)
  expect(compatiblePlaylistRecording(item, 'Tune', ['Artist'], 125000, 'Album', 'Album')).toBe(false)
  expect(compatiblePlaylistRecording(item, 'Tune', ['Artist'], 125000, 'Album', 'Album', new Set(['unknown a']))).toBe(false)
  expect(compatiblePlaylistRecording(item, 'Tune', ['Artist', 'Namesake'], 125000, 'Album', 'Album', absent)).toBe(false)
  expect(compatiblePlaylistRecording(item, 'Tune', ['Artist'], 125000, 'Live album', 'Album', absent)).toBe(false)
  expect(compatiblePlaylistRecording(item, 'Tune', ['Artist'], 125000, 'Other album', 'Album', absent)).toBe(false)
})
