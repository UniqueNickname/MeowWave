import type { DownloadInventorySnapshot, DownloadItem } from '../src/shared/platform/downloads'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { effectScope, ref } from 'vue'
import { useDownloadInventory } from '../src/features/manage-downloads'

const native = vi.hoisted(() => ({
  inventory: vi.fn(),
  priority: vi.fn(),
  status: vi.fn(),
  queue: vi.fn(),
  discover: vi.fn(),
}))
vi.mock('../src/shared/platform/downloads', async (importOriginal) => ({
  ...await importOriginal<typeof import('../src/shared/platform/downloads')>(),
  readDownloadInventorySnapshot: native.inventory,
  readPriorityDownloadedTracks: native.priority,
  readDownloadQueue: native.queue,
}))
vi.mock('../src/shared/platform', async (importOriginal) => ({
  ...await importOriginal<typeof import('../src/shared/platform')>(),
  readDownloadStatus: native.status,
  discoverCatalog: native.discover,
}))

const track: DownloadItem = {
  title: 'Present song', recording_id: 'present', artist: 'Band', album: 'Album',
  size_bytes: 1024, duration_ms: 90_000, artwork_key: 'cover',
  discovery_artist_id: 'artist', discovery_album_id: 'album',
  file_details: { delivery: 'local_import', origin: null, audio: { container: 'mp3', codec: 'mp3', bitrate: 128_000, sample_rate: 44_100 } },
}
const later = <T>() => {
  let resolve!: (value: T) => void
  const promise = new Promise<T>(done => { resolve = done })
  return { promise, resolve }
}

function setup() {
  vi.useFakeTimers()
  native.inventory.mockReset()
  native.priority.mockReset().mockResolvedValue({ items: [] })
  native.status.mockReset().mockResolvedValue(null)
  native.queue.mockReset().mockResolvedValue([{
    operation_id: 'queued', recording_id: 'pending', title: 'Pending file', phase: 'queued',
  }])
  native.discover.mockReset().mockResolvedValue(undefined)
  const profile = ref('first')
  const scope = effectScope()
  const inventory = scope.run(() => useDownloadInventory(() => profile.value))!
  return { profile, scope, inventory }
}

afterEach(() => vi.useRealTimers())

describe('profile download inventory', () => {
  it('publishes queue before the registry and never marks an unchecked row as available', async () => {
    const { inventory, scope } = setup()
    const preview = later<DownloadInventorySnapshot>()
    const registry = later<DownloadInventorySnapshot>()
    const presence = later<DownloadInventorySnapshot>()
    native.inventory.mockReturnValueOnce(preview.promise).mockReturnValueOnce(registry.promise).mockReturnValueOnce(presence.promise)
    try {
      inventory.start()
      await vi.advanceTimersByTimeAsync(0)
      expect(inventory.queuedDownloads.value).toHaveLength(1)
      expect(inventory.loaded.value).toBe(false)
      await vi.advanceTimersByTimeAsync(6_000)
      expect(native.inventory).toHaveBeenCalledTimes(1)
      expect(native.inventory).toHaveBeenLastCalledWith(undefined, false, true)
      preview.resolve({ revision: 'a', preview_total: 5000, items: [track] })
      await vi.advanceTimersByTimeAsync(0)
      expect(inventory.items.value).toEqual([track])
      expect(inventory.listComplete.value).toBe(false)
      expect(inventory.previewTotal.value).toBe(5000)
      registry.resolve({ revision: 'a', items: [track] })
      await vi.advanceTimersByTimeAsync(0)
      expect(inventory.items.value).toEqual([track])
      expect(inventory.listComplete.value).toBe(true)
      expect(inventory.checked.value).toBe(false)
      expect(inventory.downloadedIds.value.size).toBe(0)
      expect(inventory.downloadsById.value.has(track.recording_id)).toBe(false)
      expect(native.inventory).toHaveBeenLastCalledWith('a', true)

      presence.resolve({ revision: 'a', unavailable_ids: [] })
      await vi.advanceTimersByTimeAsync(0)
      expect(inventory.downloadedIds.value.has(track.recording_id)).toBe(true)
      expect(inventory.downloadsById.value.get(track.recording_id)?.file_details?.audio?.bitrate).toBe(128_000)
    } finally {
      scope.stop()
    }
  })

  it('treats a download waiting for Storage as an active pending download', async () => {
    const { inventory, scope } = setup()
    native.status.mockResolvedValue({ recording_id: 'present', phase: 'waiting', bytes: 0, error: null })
    try {
      inventory.start()
      await vi.advanceTimersByTimeAsync(0)
      expect(inventory.status.value?.phase).toBe('waiting')
      expect(inventory.downloading.value).toBe(true)
      expect(inventory.pendingIds.value.has('present')).toBe(true)
      expect(inventory.transferBusy.value).toBe(true)
      native.status.mockResolvedValue({ recording_id: 'present', phase: 'waiting', deferred: true, bytes: 0, error: null })
      await inventory.refreshJobs()
      expect(inventory.pendingIds.value.has('present')).toBe(true)
      expect(inventory.downloading.value).toBe(true)
      expect(inventory.transferBusy.value).toBe(false)
    } finally {
      scope.stop()
    }
  })

  it.each([['same asset', 'verified', 128_000], ['different asset', 'other', undefined]])(
    'uses current measured quality only for the %s',
    async (_case, asset_id, bitrate) => {
      const { inventory, scope } = setup()
      const measured = { ...track, asset_id: 'verified' }
      native.inventory.mockImplementation(async (_known, reconcile) => reconcile
        ? { revision: 'a', unavailable_ids: [] }
        : { revision: 'a', items: [measured] })
      native.priority.mockResolvedValue({ items: [{ ...track, asset_id, file_details: undefined }] })
      try {
        inventory.start()
        scope.run(() => inventory.priority(() => [track.recording_id]))
        await vi.advanceTimersByTimeAsync(0)
        expect(inventory.downloadsById.value.get(track.recording_id)?.asset_id).toBe(asset_id)
        expect(inventory.downloadsById.value.get(track.recording_id)?.file_details?.audio?.bitrate).toBe(bitrate)
      } finally {
        scope.stop()
      }
    },
  )

  it('uses only cheap revision probes while stable, then catches a removed file without retransmitting metadata', async () => {
    const { inventory, scope } = setup()
    let onDisk = true
    native.inventory.mockImplementation(async (known, reconcile) => {
      if (reconcile) return { revision: 'same', unavailable_ids: onDisk ? [] : [track.recording_id] }
      return known === 'same' ? { revision: 'same' } : { revision: 'same', items: [track] }
    })
    try {
      inventory.start()
      await vi.advanceTimersByTimeAsync(0)
      const rows = inventory.items.value
      expect(inventory.downloadedIds.value.has(track.recording_id)).toBe(true)
      await vi.advanceTimersByTimeAsync(28_000)
      expect(native.inventory.mock.calls.filter(([, check]) => check)).toHaveLength(1)
      expect(inventory.items.value).toBe(rows)
      onDisk = false
      await vi.advanceTimersByTimeAsync(2_000)
      expect(native.inventory.mock.calls.filter(([, check]) => check)).toHaveLength(2)
      expect(inventory.items.value).toBe(rows)
      expect(inventory.downloadedIds.value.has(track.recording_id)).toBe(false)
      expect(inventory.downloadsById.value.has(track.recording_id)).toBe(false)
      expect(inventory.unavailable.value?.has(track.recording_id)).toBe(true)
    } finally {
      scope.stop()
    }
  })

  it('publishes every newly saved file even when a full reconcile never returns', async () => {
    const { inventory, scope } = setup()
    const files = [1, 2, 3, 4].map(n => ({
      ...track, recording_id: `file-${n}`, asset_id: `asset-${n}`, title: `Album track ${n}`,
    }))
    let committed = false
    const held = new Promise<DownloadInventorySnapshot>(() => {})
    native.inventory.mockImplementation(async (known, reconcile) => {
      if (reconcile) return held
      const revision = committed ? 'after' : 'before'
      return known === revision ? { revision } : { revision, items: committed ? files : [] }
    })
    native.queue.mockResolvedValue([{
      operation_id: 'job', recording_id: files[0]!.recording_id, title: files[0]!.title, phase: 'queued',
    }])
    try {
      inventory.start()
      await vi.advanceTimersByTimeAsync(0)
      expect(inventory.queuedDownloads.value).toHaveLength(1)
      committed = true
      // Three of the four jobs completed before they were ever observed.
      native.queue.mockResolvedValue([])
      await vi.advanceTimersByTimeAsync(2_000)
      expect(inventory.items.value).toEqual(files)
      expect(inventory.queuedDownloads.value).toEqual([])
      expect(inventory.downloadedIds.value.size).toBe(0)
      expect(native.inventory.mock.calls.filter(([, check]) => check)).toHaveLength(1)
    } finally {
      scope.stop()
    }
  })

  it('publishes the latest window when the full metadata registry stops at two of four tracks', async () => {
    const { inventory, scope } = setup()
    const files = [1, 2, 3, 4].map(n => ({
      ...track, recording_id: `file-${n}`, asset_id: `asset-${n}`, saved_at: n,
    }))
    const held = later<DownloadInventorySnapshot>()
    let committed = false
    native.inventory.mockImplementation(async (known, reconcile, preview) => {
      if (reconcile) return { revision: 'first', unavailable_ids: [] }
      if (preview) return known === 'all-four' ? { revision: 'all-four' } : {
        revision: committed ? 'all-four' : 'first', items: committed ? [...files].reverse() : files.slice(0, 2).reverse(),
        preview_total: committed ? 4 : 2,
      }
      if (committed) return held.promise
      return { revision: 'first', items: files.slice(0, 2).reverse() }
    })
    native.queue.mockResolvedValue([])
    try {
      inventory.start()
      await vi.advanceTimersByTimeAsync(0)
      expect(inventory.items.value).toHaveLength(2)
      committed = true
      await vi.advanceTimersByTimeAsync(4_000)
      expect(inventory.items.value.map(item => item.recording_id)).toEqual([...files].reverse().map(item => item.recording_id))
      expect(inventory.downloadedIds.value.has('file-4')).toBe(false)
      held.resolve({ revision: 'first', items: files.slice(0, 2).reverse() })
      await vi.advanceTimersByTimeAsync(0)
      expect(inventory.items.value).toHaveLength(4)
      native.inventory.mockImplementation(async (_known, reconcile) => reconcile
        ? { revision: 'all-four', unavailable_ids: [] }
        : { revision: 'all-four', items: [...files].reverse() })
      await vi.advanceTimersByTimeAsync(2_000)
      expect(inventory.items.value).toHaveLength(4)
    } finally {
      scope.stop()
    }
  })

  it('rejects stale results after profile switching or mutation invalidation', async () => {
    const { inventory, profile, scope } = setup()
    const before = later<DownloadInventorySnapshot>()
    const current = { ...track, recording_id: 'only-second' }
    native.inventory.mockReturnValueOnce(before.promise)
    native.inventory.mockImplementation(async (_known, reconcile) => reconcile
      ? { revision: 'second', unavailable_ids: [] }
      : { revision: 'second', items: [current] })
    try {
      inventory.start()
      profile.value = 'second'
      before.resolve({ revision: 'first', items: [track] })
      await vi.advanceTimersByTimeAsync(0)
      expect(inventory.downloadItems.value).toEqual([current])
      expect(inventory.items.value.some(item => item.recording_id === track.recording_id)).toBe(false)
      const delayed = later<DownloadInventorySnapshot>()
      native.inventory.mockReturnValueOnce(delayed.promise)
      void inventory.refresh()
      inventory.removed(current.recording_id)
      native.inventory.mockImplementation(async (_known, reconcile) => reconcile
        ? { revision: 'third', unavailable_ids: [] }
        : { revision: 'third', items: [] })
      delayed.resolve({ revision: 'second', items: [current] })
      await vi.advanceTimersByTimeAsync(0)
      expect(inventory.items.value).toEqual([])
    } finally {
      scope.stop()
    }
  })
})

describe('native download reconciliation', () => {
  it('reads status after native queue cleanup and retires stale errors without trusting registry rows', async () => {
    const { inventory, scope } = setup()
    const old = { operation_id: 'old', recording_id: track.recording_id, title: track.title, phase: 'retry', error: 'EXTERNAL_SOURCE_MISSING' }
    let retired = false
    let currentStatus: { recording_id: string, phase: 'failed', bytes: number, error: string } | null = {
      recording_id: track.recording_id, phase: 'failed', bytes: 0, error: old.error,
    }
    const heldPresence = later<DownloadInventorySnapshot>()
    native.inventory.mockImplementation(async (known, reconcile) => reconcile
      ? heldPresence.promise
      : known === 'registry' ? { revision: 'registry' } : { revision: 'registry', items: [track] })
    native.status.mockImplementation(async () => currentStatus)
    native.queue.mockImplementation(async () => {
      if (!retired) return [old]
      await Promise.resolve()
      currentStatus = null
      return []
    })
    try {
      inventory.start()
      await vi.advanceTimersByTimeAsync(0)
      expect(inventory.items.value).toEqual([track])
      expect(inventory.downloadedIds.value.has(track.recording_id)).toBe(false)
      expect(inventory.queuedDownloads.value).toEqual([old])
      expect(inventory.status.value?.error).toBe(old.error)
      retired = true
      await inventory.refreshJobs()
      expect(inventory.queuedDownloads.value).toEqual([])
      expect(inventory.status.value).toBeNull()
      // The durable queue changed, but availability must wait for actual proof.
      expect(inventory.downloadedIds.value.has(track.recording_id)).toBe(false)
      heldPresence.resolve({ revision: 'registry', unavailable_ids: [] })
      await vi.advanceTimersByTimeAsync(0)
      expect(inventory.downloadedIds.value.has(track.recording_id)).toBe(true)
    } finally {
      scope.stop()
    }
  })

  it('does not reinsert an old failure after an acknowledged retry or erase independent file tasks', async () => {
    const { inventory, scope } = setup()
    const failed = { operation_id: 'storage:old', recording_id: track.recording_id, title: track.title, phase: 'retry' as const, error: 'EXTERNAL_SOURCE_MISSING', source_key: 'storage' }
    const manual = { ...failed, operation_id: 'local-file:other', source_key: 'local-file', error: 'INVALID_MEDIA' }
    const accepted = { ...failed, phase: 'queued' as const, error: null }
    native.queue.mockResolvedValue([failed, manual])
    const held = later<typeof failed[]>()
    try {
      await inventory.refreshJobs()
      native.queue.mockReturnValueOnce(held.promise).mockResolvedValue([accepted, manual])
      const old = inventory.refreshJobs()
      inventory.acknowledge(accepted)
      expect(inventory.queuedDownloads.value).toEqual([accepted, manual])
      held.resolve([failed, manual])
      await old
      await vi.advanceTimersByTimeAsync(0)
      expect(inventory.queuedDownloads.value).toEqual([accepted, manual])
    } finally {
      scope.stop()
    }
  })
})
