import type { ImportJob } from '../src/widgets/import-panel/model/importJobTypes'
import { invoke } from '@tauri-apps/api/core'
import { expect, it, vi } from 'vitest'
import { createImportJobs } from '../src/widgets/import-panel/model/importJobs'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn(), isTauri: vi.fn(() => true) }))

const items = [
  { line_id: 'a', title: 'Song A', artists: ['Artist'] },
  { line_id: 'b', title: 'Song B', artists: ['Artist'] },
]
const preview = { preview: { id: 'preview', items: items.map(payload => ({ line_id: payload.line_id, payload, state: 'unmatched' })) } }

it('checkpoints completed rows and resumes only unfinished work after reopening a profile', async () => {
  let saved: unknown[] = []
  const storage = {
    load: async () => ({ scope: 'profile', jobs: JSON.parse(JSON.stringify(saved)) as unknown[] }),
    save: async (_scope: string, jobs: unknown[]) => { saved = JSON.parse(JSON.stringify(jobs)) },
  }
  let release: (() => void) | undefined
  const pending = new Promise<void>(resolve => { release = resolve })
  let interrupted = false
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === 'import_preview') return preview
    if (command === 'metadata_search') return { stale: false, data: { recordings: [] } }
    if (command === 'catalog_discovery') {
      const query = (args as { request: { q: string } }).request.q
      if (query.includes('Song B') && !interrupted) await pending
      return { tracks: [], partial: false }
    }
    if (command === 'search_music') return []
    return null
  })
  const first = createImportJobs(storage)
  await first.setProfile('account')
  first.start({ source: 'json', items, initialTitle: 'Playlist' }, 'Playlist', false)
  await vi.waitFor(() => expect((saved[0] as ImportJob)?.rows.a).toBeDefined())
  await vi.waitFor(() => expect(first.activeLine.value).toBe('b'))
  await first.setProfile(null)
  interrupted = true
  release?.()
  vi.mocked(invoke).mockClear()
  const restored = createImportJobs(storage)
  await restored.setProfile('account')
  await vi.waitFor(() => expect(restored.jobs.value[0]?.phase).toBe('review'))
  expect(restored.jobs.value[0]?.rows.a).toBeDefined()
  expect(restored.jobs.value[0]?.rows.b).toBeDefined()
  expect(invoke).not.toHaveBeenCalledWith('import_preview', expect.anything())
  expect(invoke).not.toHaveBeenCalledWith('metadata_search', expect.objectContaining({ query: 'Song A' }))
})

it('does not start provider work when the initial checkpoint cannot be saved', async () => {
  vi.mocked(invoke).mockClear()
  const manager = createImportJobs({
    load: async () => ({ scope: 'profile', jobs: [] }),
    save: async () => { throw new Error('Disk unavailable') },
  })
  await manager.setProfile('account')
  manager.start({ source: 'json', items, initialTitle: 'Playlist' }, 'Playlist', false)
  await vi.waitFor(() => expect(manager.storageFailed.value).toBe(true))
  expect(invoke).not.toHaveBeenCalledWith('import_preview', expect.anything())
})


it('replays the persisted confirmation after a lost response without creating another operation', async () => {
  let saved: unknown[] = []
  const storage = {
    load: async () => ({ scope: 'profile', jobs: JSON.parse(JSON.stringify(saved)) as unknown[] }),
    save: async (_scope: string, jobs: unknown[]) => { saved = JSON.parse(JSON.stringify(jobs)) },
  }
  let confirmCalls = 0
  vi.mocked(invoke).mockReset()
  vi.mocked(invoke).mockImplementation(async (command) => {
    if (command === 'import_preview') return { preview: { id: 'preview', items: [{ line_id: 'a', payload: items[0], state: 'exact' }] } }
    if (command === 'import_confirm') {
      confirmCalls++
      if (confirmCalls === 1) throw new Error('Lost response')
      return { imported: [{ recording_id: 'recording' }], unresolved: [] }
    }
    return null
  })
  const manager = createImportJobs(storage)
  await manager.setProfile('account')
  manager.start({ source: 'json', items: [items[0]!], initialTitle: 'Playlist' }, 'Playlist', false)
  await vi.waitFor(() => expect(manager.jobs.value[0]?.phase).toBe('review'))
  manager.apply(manager.jobs.value[0]!)
  await vi.waitFor(() => expect(manager.jobs.value[0]?.phase).toBe('error'))
  const request = (saved[0] as ImportJob).confirmation
  expect(request?.operation_id).toBeTruthy()
  await manager.setProfile(null)
  const restored = createImportJobs(storage)
  await restored.setProfile('account')
  restored.resume(restored.jobs.value[0]!)
  await vi.waitFor(() => expect(restored.jobs.value[0]?.phase).toBe('completed'))
  expect(vi.mocked(invoke).mock.calls.filter(([command]) => command === 'import_confirm').map(([, args]) => args)).toEqual([
    { input: request }, { input: request },
  ])
})
