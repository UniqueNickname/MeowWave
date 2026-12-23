import type { ImportJob } from '../src/widgets/import-panel/model/importJobTypes'
import { invoke } from '@tauri-apps/api/core'
import { expect, it, vi } from 'vitest'
import { appendYandexPlaylist } from '../src/widgets/import-panel/model/yandexPlaylist'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn(), isTauri: vi.fn(() => true) }))

function fixture(): ImportJob {
  const first = { line_id: 'one', recording_id: 'first' }
  return {
    id: 'job', source: 'json', title: 'Fixture', initialTitle: 'Fixture', alsoLike: true,
    phase: 'running', autoYandex: true, playlistId: 'playlist',
    items: [], report: null, rows: { two: { choices: [], partial: false, recordingId: 'second' } },
    selected: {}, yandexDone: { one: 'imported', two: 'imported' },
    result: { preview_id: 'preview', counts: { exact: 2, probable: 0, unmatched: 0, duplicate: 0, unavailable: 0, already_imported: 0 }, playlist: { id: 'playlist', title: 'Fixture', revision: 1, item_count: 1 }, imported: [{ ...first, position: 0 }], unresolved: [], skipped: ['two'] },
    yandexRetryRequest: { preview_id: 'preview', operation_id: 'old-key', playlist_id: 'playlist', title: 'Fixture',
      resolutions: [{ line_id: 'two', recording_id: 'second' }], skip: [], also_like: true, retry_yandex: true },
  }
}

it('rekeys once on a definitive receipt mismatch and preserves resolved IDs', async () => {
  const job = fixture()
  const requests: { operation_id: string; resolutions: object[] }[] = []
  vi.mocked(invoke).mockReset()
  vi.mocked(invoke).mockImplementation(async (_, args) => {
    const input = (args as { input: typeof requests[number] }).input
    requests.push(input)
    // eslint-disable-next-line prefer-promise-reject-errors -- Tauri rejects with a serialized error code.
    if (input.operation_id === 'old-key') return Promise.reject('IDEMPOTENCY_MISMATCH')
    return { ...job.result, imported: [...job.result!.imported, { line_id: 'two', recording_id: 'second', position: 1 }] }
  })
  expect(await appendYandexPlaylist(job, { current: () => true, checkpoint: async () => true, published: async () => {} })).toBe(true)
  expect(requests).toHaveLength(2)
  expect(requests[1]?.operation_id).not.toBe('old-key')
  expect(requests[1]?.resolutions).toEqual(requests[0]?.resolutions)
  expect(job.result?.imported.map(row => row.line_id)).toEqual(['one', 'two'])
  expect(job.yandexRetryRequest).toBeUndefined()
  expect(job.diagnostics?.lines.two).toContainEqual(expect.objectContaining({ code: 'IDEMPOTENCY_REKEY' }))
})

it('does not rekey or bypass a genuine playlist content conflict', async () => {
  const job = fixture()
  vi.mocked(invoke).mockReset()
  // eslint-disable-next-line prefer-promise-reject-errors -- Tauri rejects with a serialized error code.
  vi.mocked(invoke).mockImplementation(async () => Promise.reject('SYNC_CONFLICT'))
  await expect(appendYandexPlaylist(job, { current: () => true, checkpoint: async () => true, published: async () => {} })).rejects.toBe('SYNC_CONFLICT')
  expect(invoke).toHaveBeenCalledTimes(1)
  expect(job.yandexRetryRequest?.operation_id).toBe('old-key')
  expect(job.lastFailure?.code).toBe('SYNC_CONFLICT')
})
