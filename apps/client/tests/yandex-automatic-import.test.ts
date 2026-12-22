import { invoke } from '@tauri-apps/api/core'
import { expect, it, vi } from 'vitest'
import { createImportJobs } from '../src/widgets/import-panel/model/importJobs'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn(), isTauri: vi.fn(() => true) }))

it('analyzes each distinct Yandex artist once and imports all rows in source order automatically', async () => {
  const items = [
    { line_id: 'a1', title: 'First', artists: ['pyrokinesis'], duration_ms: 123000 },
    { line_id: 'a2', title: 'Second', artists: ['pyrokinesis'], duration_ms: 124000 },
    { line_id: 'b1', title: 'Third', artists: ['Other'], duration_ms: 125000 },
    { line_id: 'a3', title: 'Fourth', artists: ['pyrokinesis'], duration_ms: 126000 },
  ]
  const order: string[] = []
  const steps: Record<string, number> = {}
  vi.mocked(invoke).mockReset()
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === 'import_preview') return { preview: {
      id: 'preview', items: items.map(item => ({
        line_id: item.line_id, state: 'exact', payload: item,
        recording: { id: item.line_id, title: item.title, artists: item.artists.map(name => ({id:name,name})), duration_ms: item.duration_ms, version_kind:'original' },
      })),
    } }
    if (command === 'import_yandex_analyze') {
      const input = (args as { input?: unknown } | undefined)?.input as { artist: string; track?: { title: string } }
      if (input.track) {
        order.push(input.track.title)
        return { choice: null }
      }
      order.push(input.artist)
      steps[input.artist] = (steps[input.artist] ?? 0) + 1
      return { done: steps[input.artist] === 2, releases_checked: steps[input.artist], releases_total: 2 }
    }
    if (command === 'import_confirm') return { playlist: { id: 'playlist' }, imported: items.map(item => ({ line_id: item.line_id, recording_id: item.line_id })), skipped: [], unresolved: [] }
    if (command === 'sync_snapshot') return {}
    return null
  })
  const manager = createImportJobs()
  const id = manager.start({ source: 'yandex', items, initialTitle: 'Playlist' }, 'Playlist', false)
  expect(id).toBeTruthy()
  await vi.waitFor(() => expect(manager.jobs.value[0]?.phase).toBe('completed'))
  expect(order).toEqual(['pyrokinesis', 'pyrokinesis', 'First', 'Second', 'Other', 'Other', 'Third', 'Fourth'])
  expect(manager.jobs.value[0]?.yandexDone).toEqual({ a1:'imported',a2:'imported',b1:'imported',a3:'imported' })
  expect(vi.mocked(invoke).mock.calls.filter(([command]) => command === 'import_confirm')).toHaveLength(1)
  expect(invoke).toHaveBeenCalledWith('import_confirm', { input: expect.objectContaining({
    resolutions: items.map(item => ({ line_id: item.line_id, recording_id: item.line_id })),
    skip: [],
  }) })
})

it('retries only failed rows after completion without creating a new playlist', async () => {
  const items = [
    { line_id: 'a', title: 'First', artists: ['Artist'], duration_ms: 123000 },
    { line_id: 'b', title: 'Missing', artists: ['Artist'], duration_ms: 124000 },
  ]
  let retry = false
  const calls: string[] = []
  vi.mocked(invoke).mockReset()
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === 'import_preview') return { preview: { id: 'preview', items: [
      { line_id: 'a', state: 'exact', payload: items[0], recording: { id: 'recording-a', title:'First', artists: [{id:'artist',name:'Artist'}], duration_ms:123000,version_kind:'original' } },
      { line_id: 'b', state: 'unmatched', payload: items[1] },
    ] } }
    if (command === 'import_yandex_analyze') {
      const input = (args as { input?: unknown } | undefined)?.input as { artist: string; track?: { title: string } }
      calls.push(input.track?.title ?? 'analyze')
      return input.track
        ? { partial: !retry && input.track.title === 'Missing', choice: retry && input.track.title === 'Missing' ? { id:'mc-t-42',title:'Missing',artists:['Artist'],duration_ms:124000,album:'Album',release_type:'album' } : null }
        : { done: true }
    }
    if (command === 'import_metadata_lookup') return { providers: ['monochrome'], tracks: [] }
    if (command === 'discovery_import_recording') return { id:'recording-b' }
    if (command === 'import_confirm') {
      const input = (args as { input?: unknown } | undefined)?.input as { retry_yandex?: boolean }
      return { preview_id:'preview',playlist:{id:'playlist'},imported: input.retry_yandex
        ? [{line_id:'a',recording_id:'recording-a'},{line_id:'b',recording_id:'recording-b'}]
        : [{line_id:'a',recording_id:'recording-a'}],skipped: input.retry_yandex ? [] : ['b'],unresolved: [] }
    }
    return null
  })
  const manager = createImportJobs()
  manager.start({ source:'yandex',items,initialTitle:'Playlist' },'Playlist',false)
  await vi.waitFor(() => expect(manager.jobs.value[0]?.phase).toBe('completed'))
  expect(manager.jobs.value[0]?.yandexDone?.b).toBe('unavailable')
  retry = true
  manager.retryYandex(manager.jobs.value[0]!)
  await vi.waitFor(() => expect(manager.jobs.value[0]?.phase).toBe('completed'))
  expect(calls).toEqual(['analyze','First','Missing','Missing'])
  expect(manager.jobs.value[0]?.yandexDone?.b).toBe('imported')
  expect(invoke).toHaveBeenCalledWith('import_confirm', { input: expect.objectContaining({
    retry_yandex: true, preview_id:'preview', playlist_id:'playlist', resolutions:[{line_id:'b',recording_id:'recording-b'}],
  }) })
})
