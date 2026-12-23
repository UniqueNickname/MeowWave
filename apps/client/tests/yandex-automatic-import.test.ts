import { invoke } from '@tauri-apps/api/core'
import { expect, it, vi } from 'vitest'
import { createImportJobs } from '../src/widgets/import-panel/model/importJobs'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn(), isTauri: vi.fn(() => true) }))

it.each(['yandex', 'csv', 'json', 'm3u', 'm3u8'] as const)('analyzes each distinct %s artist once and imports all rows in source order automatically', async (source) => {
  const items = [
    { line_id: 'a1', title: 'First', artists: ['pyrokinesis'], duration_ms: 123000 },
    { line_id: 'a2', title: 'Second', artists: ['pyrokinesis'], duration_ms: 124000 },
    { line_id: 'b1', title: 'Third', artists: ['Other'], duration_ms: 125000 },
    { line_id: 'a3', title: 'Fourth', artists: ['pyrokinesis'], duration_ms: 126000 },
  ]
  const order: string[] = []
  const imported: { line_id: string; recording_id: string }[] = []
  const steps: Record<string, number> = {}
  vi.mocked(invoke).mockReset()
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === 'import_metadata_lookup') return { providers: ['monochrome'], ai_enabled: true }
    if (command === 'import_preview') {
      expect((args as { input: { source: string } }).input.source).toBe(source)
      return { preview: {
      id: 'preview', items: items.map(item => ({
        line_id: item.line_id, state: 'exact', payload: item,
        recording: { id: item.line_id, title: item.title, artists: item.artists.map(name => ({id:name,name})), duration_ms: item.duration_ms, version_kind:'original' },
      })),
    } }
    }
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
    if (command === 'import_confirm') {
      const input = (args as { input: { retry_yandex?: boolean; resolutions: typeof imported; skip: string[] } }).input
      if (!input.retry_yandex) {
        expect(order).toEqual([])
        expect(input.skip).toEqual(items.map(item => item.line_id))
        order.push('create')
      } else {
        expect(input.resolutions).toHaveLength(1)
        imported.push(...input.resolutions)
        order.push(`append:${input.resolutions[0]!.line_id}`)
      }
      return { preview_id: 'preview', playlist: { id: 'playlist' }, imported: [...imported], skipped: [], unresolved: [] }
    }
    if (command === 'sync_snapshot') return {}
    return null
  })
  const manager = createImportJobs()
  const id = manager.start({ source, items, initialTitle: 'Playlist' }, 'Playlist', false)
  expect(id).toBeTruthy()
  await vi.waitFor(() => expect(manager.jobs.value[0]?.phase).toBe('completed'))
  expect(order).toEqual(['create', 'pyrokinesis', 'pyrokinesis', 'First', 'append:a1', 'Second', 'append:a2', 'Other', 'Other', 'Third', 'append:b1', 'Fourth', 'append:a3'])
  expect(manager.jobs.value[0]?.yandexDone).toEqual({ a1:'imported',a2:'imported',b1:'imported',a3:'imported' })
  expect(manager.jobs.value[0]?.yandexTiming).toMatchObject({ artists: 2, tracks: 4 })
  expect(vi.mocked(invoke).mock.calls.filter(([command]) => command === 'import_confirm')).toHaveLength(5)
  expect(imported).toEqual(items.map(item => ({ line_id: item.line_id, recording_id: item.line_id })))
})

it('retries only failed rows after completion without creating a new playlist', async () => {
  const items = [
    { line_id: 'a', title: 'First', artists: ['Artist'], duration_ms: 123000 },
    { line_id: 'b', title: 'Missing', artists: ['Artist'], duration_ms: 124000 },
  ]
  let retry = false
  const calls: string[] = []
  const imported: { line_id: string; recording_id: string }[] = []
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
      const input = (args as { input: { retry_yandex?: boolean; resolutions: typeof imported } }).input
      if (input.retry_yandex) imported.push(...input.resolutions)
      return { preview_id:'preview',playlist:{id:'playlist'},imported:[...imported],skipped: items.filter(item => !imported.some(row => row.line_id === item.line_id)).map(item => item.line_id),unresolved: [] }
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

it('replays a lost append response before analyzing the next song', async () => {
  const items = [
    { line_id: 'one', title: 'One', artists: ['Artist'], duration_ms: 123000 },
    { line_id: 'two', title: 'Two', artists: ['Artist'], duration_ms: 124000 },
  ]
  const saved = new Map<string, {line_id:string;recording_id:string}>()
  const operations: string[] = []
  let firstResponseLost = true
  let creates = 0
  vi.mocked(invoke).mockReset()
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === 'import_preview') return { preview:{ id:'preview',items:items.map(item => ({
      line_id:item.line_id,state:'exact',payload:item,recording:{id:item.line_id,title:item.title,artists:[{id:'artist',name:'Artist'}],duration_ms:item.duration_ms,version_kind:'original'},
    })) } }
    if (command === 'import_yandex_analyze') {
      const input = (args as {input:{track?:{title:string}}}).input
      return input.track ? {choice:null} : {done:true}
    }
    if (command === 'import_confirm') {
      const input = (args as {input:{retry_yandex?:boolean;operation_id:string;resolutions:{line_id:string;recording_id:string}[]}}).input
      if (!input.retry_yandex) creates++
      else {
        operations.push(input.operation_id)
        for (const item of input.resolutions) saved.set(item.line_id,item)
        if (firstResponseLost) { firstResponseLost = false; throw new Error('response lost') }
      }
      return {preview_id:'preview',playlist:{id:'playlist'},imported:[...saved.values()],skipped:[],unresolved:[]}
    }
    return null
  })
  const manager = createImportJobs()
  manager.start({source:'yandex',items,initialTitle:'Playlist'},'Playlist',false)
  await vi.waitFor(() => expect(manager.jobs.value[0]?.phase).toBe('error'))
  expect(saved.size).toBe(1)
  expect(manager.jobs.value[0]?.lastFailure).toMatchObject({ stage: 'append_playlist', line: 'one', code: 'UNEXPECTED_ERROR' })
  expect(manager.jobs.value[0]?.result?.playlist.id).toBe('playlist')
  const pending = manager.jobs.value[0]?.yandexRetryRequest?.operation_id
  expect(pending).toBe(operations[0])
  manager.resume(manager.jobs.value[0]!)
  await vi.waitFor(() => expect(manager.jobs.value[0]?.phase).toBe('completed'))
  expect(creates).toBe(1)
  expect(operations[1]).toBe(pending)
  expect([...saved.keys()]).toEqual(['one','two'])
  expect(manager.jobs.value[0]?.result?.imported).toHaveLength(2)
})
