import type { ImportJob } from '../src/widgets/import-panel/model/importJobTypes'
import { invoke } from '@tauri-apps/api/core'
import { expect, it, vi } from 'vitest'
import { createImportJobs } from '../src/widgets/import-panel/model/importJobs'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn(), isTauri: vi.fn(() => true) }))

it('upgrades a paused manual JSON import without losing its source or creating a second playlist', async () => {
  const item = { line_id: 'a', title: 'Song', artists: ['Artist'], duration_ms: 125000 }
  const old: ImportJob = {
    id: 'old-job', source: 'json', items: [item], initialTitle: 'Nyan', title: 'Nyan',
    phase: 'paused', playlistId: 'playlist', alsoLike: true, report: null, result: null,
    rows: { a: { choices: [], partial: true, recordingId: 'old-candidate' } },
    selected: { a: 'old-candidate' },
  }
  let saved: unknown[] = [old]
  const calls: string[] = []
  vi.mocked(invoke).mockReset()
  vi.mocked(invoke).mockImplementation(async (name, args) => {
    if (name === 'import_metadata_lookup') return { providers: ['monochrome'], ai_enabled: true }
    if (name === 'import_preview') {
      expect(args).toEqual({ input: { source: 'json', items: [item] } })
      return { preview: { id: 'preview', items: [{ line_id: 'a', state: 'exact', payload: item,
        recording: { id: 'new-candidate', title: 'Song', artists: [{ id: 'artist', name: 'Artist' }], duration_ms: 125000 },
      }] } }
    }
    if (name === 'import_yandex_analyze') {
      const input = (args as { input: { track?: unknown; artist: string } }).input
      calls.push(input.track ? 'track' : 'artist')
      return input.track ? { choice: null } : { done: true }
    }
    if (name === 'import_confirm') {
      const input = (args as { input: { retry_yandex?: boolean; resolutions: unknown[]; playlist_id: string } }).input
      expect(input.playlist_id).toBe('playlist')
      calls.push(input.retry_yandex ? 'append' : 'create')
      expect(input.resolutions).toEqual(input.retry_yandex ? [{ line_id: 'a', recording_id: 'new-candidate' }] : [])
      return { preview_id: 'preview', playlist: { id: 'playlist' }, imported: input.resolutions, skipped: [], unresolved: [] }
    }
    return null
  })
  const manager = createImportJobs({
    load: async () => ({ scope: 'profile', jobs: saved }),
    save: async (_scope, jobs) => { saved = JSON.parse(JSON.stringify(jobs)) },
  })
  await manager.setProfile('account')
  const job = manager.jobs.value[0]!
  expect(job).toMatchObject({ id: old.id, playlistId: old.playlistId, phase: 'paused', autoYandex: true, rows: {}, selected: {} })
  expect((saved[0] as ImportJob).autoYandex).toBe(true)
  expect(calls).toEqual([])
  manager.resume(job)
  await vi.waitFor(() => expect(job.phase).toBe('completed'))
  expect(calls).toEqual(['create', 'artist', 'track', 'append'])
  expect(job.result?.imported).toEqual([{ line_id: 'a', recording_id: 'new-candidate' }])
})
