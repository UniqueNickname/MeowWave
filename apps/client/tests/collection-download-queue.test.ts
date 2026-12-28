import type { CatalogTrack } from '../src/shared/platform'
import type { QueuedDownload } from '../src/shared/platform/downloads'
import { invoke } from '@tauri-apps/api/core'
import { expect, it, vi } from 'vitest'
import { createApp, h, ref } from 'vue'
import { provideAlbumDownloadQueue } from '../src/features/discover-music'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn(), isTauri: () => true }))

function entry(id: string) {
  const track: CatalogTrack = { id, title: id, artists: [], version_kind: 'master' }
  return { kind: 'catalog' as const, track }
}

it('cancels only the chosen collection and ignores a late page', async () => {
  const busy = ref(true)
  let queue!: ReturnType<typeof provideAlbumDownloadQueue>
  const app = createApp({
    setup() {
      queue = provideAlbumDownloadQueue(() => 'profile', () => [], () => [], () => busy.value)
      return () => h('div')
    },
  })
  app.mount(document.createElement('div'))
  let finish!: (value: { entries: ReturnType<typeof entry>[]; next: string | null }) => void
  const late = new Promise<{ entries: ReturnType<typeof entry>[]; next: string | null }>(resolve => { finish = resolve })
  const unavailable = vi.fn()
  vi.mocked(invoke).mockReset()
  try {
    const first = queue.enqueuePages([entry('shared'), entry('only-first')], 'next', () => late, unavailable, { id: 'a', title: 'First' })
    await queue.enqueuePages([entry('shared'), entry('only-second')], null, async () => ({ entries: [], next: null }), unavailable, { id: 'b', title: 'Second' })
    expect(queue.rows.value.map(row => row.recording_id)).toEqual(['shared', 'only-first', 'only-second'])
    queue.cancelCollection('a')
    finish({ entries: [entry('late')], next: null })
    await first
    expect(queue.rows.value.map(row => row.recording_id)).toEqual(['shared', 'only-second'])
    expect(queue.active('a')).toBe(false)
    expect(queue.active('b')).toBe(true)
    busy.value = false
    await vi.waitFor(() => expect(queue.rows.value).toHaveLength(0))
    expect(vi.mocked(invoke).mock.calls.filter(([name]) => name === 'download_start')).toEqual([
      ['download_start', { recordingId: 'shared' }],
      ['download_start', { recordingId: 'only-second' }],
    ])
    expect(unavailable).not.toHaveBeenCalled()
  } finally {
    app.unmount()
  }
})

it('retains an explicit collection request when a native download reason disappears', async () => {
  const native = ref<QueuedDownload[]>([{ operation_id: 'auto:shared', recording_id: 'shared', title: 'Shared', phase: 'queued', error: null }])
  let queue!: ReturnType<typeof provideAlbumDownloadQueue>
  const app = createApp({
    setup() {
      queue = provideAlbumDownloadQueue(() => 'profile', () => native.value, () => [], () => false)
      return () => h('div')
    },
  })
  app.mount(document.createElement('div'))
  vi.mocked(invoke).mockReset()
  try {
    await queue.enqueuePages([entry('shared')], null, async () => ({ entries: [], next: null }), vi.fn(), { id: 'album', title: 'Album' })
    expect(queue.active('album')).toBe(true)
    expect(invoke).not.toHaveBeenCalledWith('download_start', expect.anything())
    native.value = []
    await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith('download_start', { recordingId: 'shared' }))
    await vi.waitFor(() => expect(queue.active('album')).toBe(false))
  } finally {
    app.unmount()
  }
})

it('queues an explicit YouTube source without blocking another transfer', async () => {
  const busy = ref(false)
  let queue!: ReturnType<typeof provideAlbumDownloadQueue>
  const app = createApp({
    setup() {
      queue = provideAlbumDownloadQueue(() => 'profile', () => [], () => [], () => busy.value)
      return () => h('div')
    },
  })
  app.mount(document.createElement('div'))
  vi.mocked(invoke).mockReset()
  vi.mocked(invoke).mockRejectedValueOnce('EXTERNAL_SOURCE_MISSING')
  try {
    queue.enqueueTrack(entry('missing'))
    await vi.waitFor(() => expect(queue.rows.value[0]?.phase).toBe('retry'))
    const failed = queue.rows.value[0]!
    busy.value = true
    expect(queue.retryYoutube(failed, 'abcdefghijk')).toBe(true)
    expect(queue.rows.value[0]?.phase).toBe('queued')
    expect(queue.retryYoutube(failed, 'abcdefghijk')).toBe(false)
    expect(invoke).toHaveBeenCalledTimes(1)
    busy.value = false
    await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith('download_start', {
      recordingId: 'missing', youtubeId: 'abcdefghijk',
    }))
    await vi.waitFor(() => expect(queue.rows.value).toHaveLength(0))
  } finally {
    app.unmount()
  }
})

it('deduplicates manual requests and retains them after collection cancellation', async () => {
  const busy = ref(true)
  let queue!: ReturnType<typeof provideAlbumDownloadQueue>
  const app = createApp({
    setup() {
      queue = provideAlbumDownloadQueue(() => 'profile', () => [], () => [], () => busy.value)
      return () => h('div')
    },
  })
  app.mount(document.createElement('div'))
  vi.mocked(invoke).mockReset()
  try {
    await queue.enqueuePages([entry('shared'), entry('album-only')], null, async () => ({ entries: [], next: null }), vi.fn(), { id: 'album', title: 'Album' })
    queue.enqueueTrack(entry('shared'))
    queue.enqueueTrack(entry('shared'))
    queue.enqueueTrack(entry('manual-only'))
    queue.cancelCollection('album')
    expect(queue.rows.value.map(row => row.recording_id)).toEqual(['shared', 'manual-only'])
    expect(queue.active('album')).toBe(false)
    busy.value = false
    await vi.waitFor(() => expect(queue.rows.value).toHaveLength(0))
    expect(vi.mocked(invoke).mock.calls.filter(([name]) => name === 'download_start')).toEqual([
      ['download_start', { recordingId: 'shared' }],
      ['download_start', { recordingId: 'manual-only' }],
    ])
  } finally {
    app.unmount()
  }
})

it('passes an explicit duration override only for a manually selected YouTube link', async () => {
  let queue!: ReturnType<typeof provideAlbumDownloadQueue>
  const app = createApp({
    setup() {
      queue = provideAlbumDownloadQueue(() => 'profile', () => [], () => [], () => false)
      return () => h('div')
    },
  })
  app.mount(document.createElement('div'))
  vi.mocked(invoke).mockReset()
  vi.mocked(invoke).mockRejectedValueOnce('EXTERNAL_SOURCE_MISSING')
  try {
    queue.enqueueTrack(entry('missing'))
    await vi.waitFor(() => expect(queue.rows.value[0]?.phase).toBe('retry'))
    expect(queue.retryYoutube(queue.rows.value[0]!, 'abcdefghijk', true)).toBe(true)
    await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith('download_start', {
      recordingId: 'missing', youtubeId: 'abcdefghijk', ignoreDuration: true,
    }))
    await vi.waitFor(() => expect(queue.rows.value).toHaveLength(0))
  } finally {
    app.unmount()
  }
})

it('keeps a committed track visible until publication without blocking the next download', async () => {
  let publish!: () => void
  const handoff = new Promise<void>(resolve => { publish = resolve })
  const profile = ref('first')
  let queue!: ReturnType<typeof provideAlbumDownloadQueue>
  const app = createApp({
    setup() {
      queue = provideAlbumDownloadQueue(() => profile.value, () => [], () => [], () => false, track =>
        track.id === 'first' ? handoff : Promise.resolve())
      return () => h('div')
    },
  })
  app.mount(document.createElement('div'))
  vi.mocked(invoke).mockReset()
  try {
    queue.enqueueTrack(entry('first'))
    queue.enqueueTrack(entry('second'))
    await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith('download_start', { recordingId: 'second' }))
    expect(queue.rows.value).toMatchObject([{ recording_id: 'first', phase: 'committing' }])
    publish()
    await vi.waitFor(() => expect(queue.rows.value).toHaveLength(0))
  } finally {
    app.unmount()
  }
})

it.each(['DOWNLOAD_STORAGE_WAITING', 'DOWNLOAD_WAITING_FOR_SOURCE'])('keeps an accepted Storage request pending for %s without reporting failure or completion', async (waitingCode) => {
  const native = ref<QueuedDownload[]>([])
  const completed = vi.fn()
  let queue!: ReturnType<typeof provideAlbumDownloadQueue>
  const app = createApp({
    setup() {
      queue = provideAlbumDownloadQueue(() => 'profile', () => native.value, () => [], () => false, completed)
      return () => h('div')
    },
  })
  app.mount(document.createElement('div'))
  vi.mocked(invoke).mockReset()
  vi.mocked(invoke).mockRejectedValueOnce(waitingCode).mockResolvedValue(undefined)
  try {
    queue.enqueueTrack(entry('storage-pending'))
    queue.enqueueTrack(entry('next'))
    await vi.waitFor(() => {
      expect(queue.rows.value).toHaveLength(1)
      expect(queue.rows.value[0]).toMatchObject({ recording_id: 'storage-pending', phase: 'syncing', error: null, source_key: 'storage' })
      expect(completed).toHaveBeenCalledTimes(1)
      expect(completed).toHaveBeenCalledWith(entry('next').track, true)
    })
    expect(queue.pending(entry('storage-pending'))).toBe(true)
    native.value = [{ operation_id: 'storage:pending', recording_id: 'storage-pending', title: 'Pending', phase: 'waiting', error: null, source_key: 'storage' }]
    await vi.waitFor(() => expect(queue.pending(entry('storage-pending'))).toBe(true))
    await vi.waitFor(() => expect(queue.rows.value[0]?.phase).toBe('syncing'))
  } finally {
    app.unmount()
  }
})

it('follows a newly accepted native transfer instead of displaying the earlier album error', async () => {
  const native = ref<QueuedDownload[]>([])
  let queue!: ReturnType<typeof provideAlbumDownloadQueue>
  const app = createApp({
    setup() {
      queue = provideAlbumDownloadQueue(() => 'profile', () => native.value, () => [], () => false)
      return () => h('div')
    },
  })
  app.mount(document.createElement('div'))
  vi.mocked(invoke).mockReset()
  vi.mocked(invoke).mockRejectedValueOnce('EXTERNAL_SOURCE_MISSING')
  try {
    queue.enqueueTrack(entry('storage-pending'))
    await vi.waitFor(() => expect(queue.rows.value[0]?.phase).toBe('retry'))
    native.value = [{ operation_id: 'storage:new', recording_id: 'storage-pending', title: 'Pending', phase: 'waiting', error: null, source_key: 'storage' }]
    await vi.waitFor(() => expect(queue.rows.value[0]).toMatchObject({ phase: 'syncing', error: null, source_key: 'storage' }))
    expect(invoke).toHaveBeenCalledTimes(1)
    native.value = [{ ...native.value[0]!, phase: 'retry', error: 'INVALID_MEDIA' }]
    await vi.waitFor(() => expect(queue.rows.value).toHaveLength(0))
    expect(invoke).toHaveBeenCalledTimes(1)
  } finally {
    app.unmount()
  }
})


it('bulk cancellation fences a late collection request before it can enqueue tracks', async () => {
  let queue!: ReturnType<typeof provideAlbumDownloadQueue>
  const app = createApp({ setup() {
    queue = provideAlbumDownloadQueue(() => 'profile', () => [], () => [], () => false)
    return () => h('div')
  } })
  app.mount(document.createElement('div'))
  let finish!: () => void
  vi.mocked(invoke).mockReset()
  vi.mocked(invoke).mockImplementation(command => command === 'request_storage_downloads'
    ? new Promise<void>(resolve => { finish = resolve }) : Promise.resolve(undefined))
  try {
    const request = queue.enqueuePages([entry('first')], 'next', async () => ({ entries: [entry('late')], next: null }), vi.fn(), { id: 'bulk', title: 'Bulk' })
    const drained = queue.cancelAll()
    finish()
    await drained
    expect(vi.mocked(invoke).mock.calls.filter(([name]) => name === 'download_cancel_all')).toHaveLength(2)
    await request
    expect(queue.rows.value).toHaveLength(0)
    expect(queue.collectionRows.value).toHaveLength(0)
    expect(invoke).not.toHaveBeenCalledWith('download_start', expect.anything())
  } finally { app.unmount() }
})
