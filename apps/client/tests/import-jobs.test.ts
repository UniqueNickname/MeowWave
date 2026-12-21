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
    if (command === 'import_metadata_lookup') {
      if (!args) return { providers: ['monochrome'] }
      const query = String('title' in args ? args.title : '')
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
  expect(invoke).not.toHaveBeenCalledWith('import_metadata_lookup', expect.objectContaining({ title: 'Song A' }))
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


it('automatically prepares the original edition of a saved review job without redoing lookup or creating a playlist', async () => {
  const item = { line_id: 'a', title: '残響散歌', artists: ['Aimer'] }
  const exact = { kind: 'discovery' as const, id: '101', title: item.title, artists: item.artists, album: item.title, length: 184000 }
  const savedJob: ImportJob = {
    id: 'job', source: 'json', title: 'Playlist', initialTitle: 'Playlist', items: [item],
    sourceAlbums: { a: item.title }, alsoLike: false, phase: 'review', result: null,
    report: {
      preview: {
        id: 'preview', source: 'json', checksum: 'fixture', state: 'open',
        counts: { exact: 0, probable: 0, unmatched: 1, duplicate: 0, unavailable: 0, already_imported: 0 },
        created_at: '2026-12-14T00:00:00Z', expires_at: '2026-12-15T00:00:00Z',
        items: [{ position: 0, line_id: 'a', state: 'unmatched', payload: item, candidates: [], already_imported: false }],
      },
    },
    rows: { a: { choices: [exact, { ...exact, id: '102', album: 'Live Tour', length: 225000 }], partial: false, searchedAudioProviders: [], rejectedAudioIds: [] } },
    selected: {}, playlistId: 'playlist',
  }
  let saved: unknown[] = [savedJob]
  vi.mocked(invoke).mockReset()
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === 'import_metadata_lookup') return { providers: ['deezer'] }
    if (command === 'discovery_import_recording') {
      expect(args).toEqual({ providerId: '101', collectionImport: true })
      expect((saved[0] as ImportJob).rows.a?.pending?.operationId).toBeTruthy()
      return { id: 'canonical' }
    }
    return null
  })
  const manager = createImportJobs({
    load: async () => ({ scope: 'profile', jobs: saved }),
    save: async (_scope: string, jobs: unknown[]) => { saved = JSON.parse(JSON.stringify(jobs)) },
  })
  await manager.setProfile('account')
  await vi.waitFor(() => expect((saved[0] as ImportJob).rows.a?.recordingId).toBe('canonical'))
  expect((saved[0] as ImportJob).rows.a?.automatic).toBe(true)
  expect(vi.mocked(invoke).mock.calls.filter(([command, args]) => command !== 'import_metadata_lookup' || args).map(([command]) => command)).toEqual(['discovery_import_recording'])
})

it('keeps already confirmed Yandex matches but discards disabled unresolved candidates after reopening', async () => {
  const pendingChoice = {
    kind: 'discovery' as const, id: 'mc-t-100', title: 'Song B', artists: ['Artist'], length: 120000,
  }
  const saved = [{
    id: 'job', source: 'yandex', title: 'Yandex likes', initialTitle: 'Yandex likes',
    items, alsoLike: false, phase: 'review', result: null, report: preview,
    rows: {
      a: { choices: [], partial: false, recordingId: 'canonical-a' },
      b: { choices: [pendingChoice], partial: false, pending: { choice: pendingChoice, operationId: 'old' } },
    },
    selected: {}, playlistId: 'playlist',
  }]
  vi.mocked(invoke).mockReset()
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    expect(command).toBe('import_metadata_lookup')
    expect(args).toBeUndefined()
    return { providers: [] }
  })
  const manager = createImportJobs({ load: async () => ({ scope: 'profile', jobs: saved }), save: async () => {} })
  await manager.setProfile('account')
  const rows = manager.jobs.value[0]?.rows
  expect(rows?.a?.recordingId).toBe('canonical-a')
  expect(rows?.b).toMatchObject({ choices: [], disabled: true })
  expect(rows?.b?.pending).toBeUndefined()
  expect(vi.mocked(invoke).mock.calls.map(([command]) => command)).toEqual(['import_metadata_lookup'])
})
