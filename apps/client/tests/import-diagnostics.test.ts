import type { ImportJob } from '../src/widgets/import-panel/model/importJobTypes'
import { invoke } from '@tauri-apps/api/core'
import { expect, it, vi } from 'vitest'
import { diagnosticCode, unresolvedDiagnosticRows } from '../src/widgets/import-panel/model/importDiagnostics'
import { createImportJobs } from '../src/widgets/import-panel/model/importJobs'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn(), isTauri: vi.fn(() => true) }))

it('resumes a JSON job with a rejected pending append, preserves 14 committed rows and continues in source order', async () => {
  const items = Array.from({ length: 18 }, (_, i) => ({
    line_id: String(i + 1), title: `Song ${i + 1}`, artists: ['Artist'], duration_ms: 120000,
  }))
  const imported = items.slice(0, 14).map(item => ({ line_id: item.line_id, recording_id: item.line_id }))
  const playlist = { id: 'playlist', title: 'Fixture' }
  const preview = { id: 'preview', items: items.map((item, i) => ({
    line_id: item.line_id, state: i === 16 ? 'unmatched' : 'exact', payload: item, ...(i === 16 ? {} : {
      recording: { id: item.line_id, title: item.title, artists: [{ id: 'artist', name: 'Artist' }], duration_ms: 120000 },
    }),
  })) }
  const pending = { preview_id: 'preview', operation_id: 'previous-request', playlist_id: 'playlist', title: 'Fixture',
    resolutions: [{ line_id: '15', recording_id: '15' }], skip: [], also_like: true, retry_yandex: true }
  let state: unknown[] = [{
    id: 'job', source: 'json', items, title: 'Fixture', initialTitle: 'Fixture', alsoLike: true,
    phase: 'error', error: true, autoYandex: true, playlistId: 'playlist', report: { preview },
    result: { preview_id: 'preview', playlist, imported, skipped: [], unresolved: [] },
    rows: Object.fromEntries(items.slice(0, 15).map(item => [item.line_id, { choices: [], partial: false, recordingId: item.line_id }])),
    selected: {}, yandexAnalyzed: { artist: true },
    yandexDone: Object.fromEntries(items.slice(0, 15).map(item => [item.line_id, 'imported'])),
    yandexRetryRequest: pending,
  }]
  const manager = createImportJobs({
    load: async () => ({ scope: 'fixture', jobs: structuredClone(state) }),
    save: async (_, jobs) => { state = structuredClone(jobs) },
  })
  const calls: string[] = []
  vi.mocked(invoke).mockReset()
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === 'import_confirm') {
      const input = (args as { input: typeof pending }).input
      calls.push(input.operation_id)
      // eslint-disable-next-line prefer-promise-reject-errors -- Tauri rejects with the serialized error code.
      if (input.operation_id === 'previous-request') return Promise.reject('TRACK_NOT_FOUND')
      expect(input.playlist_id).toBe('playlist')
      imported.push(...input.resolutions)
      return { preview_id: 'preview', playlist, imported: [...imported], skipped: [], unresolved: [] }
    }
    if (command === 'import_yandex_analyze') return { choice: null, done: true }
    if (command === 'import_metadata_lookup') return { providers: ['monochrome'], tracks: [], partial: false }
    return null
  })
  await manager.setProfile('fixture')
  const job = manager.jobs.value[0]!
  expect(unresolvedDiagnosticRows(job).map(row => [row.line, row.state])).toEqual([['15', 'pending_append']])
  manager.resume(job)
  await vi.waitFor(() => expect(job.phase).toBe('completed'))
  expect(job.yandexDone?.['15']).toBe('unavailable')
  expect(job.yandexDone?.['17']).toBe('missing')
  expect(job.result?.imported.map(row => row.line_id)).toEqual([...items.slice(0, 14).map(row => row.line_id), '16', '18'])
  expect(job.yandexRetryRequest).toBeUndefined()
  expect(calls).toHaveLength(3)
  expect(calls[0]).toBe('previous-request')
  const restored = state[0] as ImportJob
  expect(restored.diagnostics?.lines['15']).toContainEqual(expect.objectContaining({ stage: 'append_playlist', code: 'TRACK_NOT_FOUND' }))
  expect(restored.diagnostics?.lines['17']).toContainEqual(expect.objectContaining({ stage: 'lookup', provider: 'monochrome', code: 'PROVIDER_NO_MATCH' }))
  expect(unresolvedDiagnosticRows(restored).map(row => [row.line, row.state])).toEqual([['15', 'unavailable'], ['17', 'missing']])
  expect(invoke).not.toHaveBeenCalledWith('import_preview', expect.anything())
})

it('does not expose exception text or credentials in the journal', () => {
  expect(diagnosticCode({ code: 'SERVICE_UNAVAILABLE', url: 'https://private.invalid/token' })).toBe('SERVICE_UNAVAILABLE')
  expect(diagnosticCode(new Error('Bearer SECRET_TOKEN'))).toBe('UNEXPECTED_ERROR')
  expect(diagnosticCode('https://private.invalid/token')).toBe('UNEXPECTED_ERROR')
})
