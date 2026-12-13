import type { DownloadItem, DownloadStatus } from '../../../shared/platform'
import type { QueuedDownload } from '../../../shared/platform/downloads'
import { computed, onUnmounted, ref, shallowRef } from 'vue'
import { downloadDiscoveryId } from '../../../entities/playback-queue'
import { discoverCatalog, readDownloads, readDownloadStatus } from '../../../shared/platform'
import { readCatalogArtwork } from '../../../shared/platform/catalog'
import { readDiscoveryArtwork } from '../../../shared/platform/discovery'
import { isPendingDownload, readDownloadInventoryRevision, readDownloadQueue } from '../../../shared/platform/downloads'

const inventoryInterval = 30_000
const activePhases = new Set(['resolving', 'downloading', 'verifying', 'committing'])

/** The native profile registry, not server-side availability or last job status. */
export function useDownloadInventory() {
  const downloadedIds = shallowRef<ReadonlySet<string>>(new Set())
  const downloadItems = shallowRef<DownloadItem[]>([])
  const queuedDownloads = shallowRef<QueuedDownload[]>([])
  const queuedIds = shallowRef<ReadonlySet<string>>(new Set())
  const status = ref<DownloadStatus | null>(null)
  const manualId = ref<string>()
  const activeDownloadId = computed(() => manualId.value ?? (status.value && activePhases.has(status.value.phase) ? status.value.recording_id : undefined))
  const downloading = computed(() => Boolean(activeDownloadId.value))
  const pendingIds = computed(() => new Set([...queuedIds.value, ...(activeDownloadId.value ? [activeDownloadId.value] : [])]))
  let revision = 0
  let disposed = false
  let timer: ReturnType<typeof setInterval> | undefined
  let polling = false
  let lastInventory = 0
  let inventoryInFlight = false
  let inventoryStamp: string | undefined
  let recovering = false
  let recoverAfter = 0
  const attempted = new Set<string>()
  const artworkAttempted = new Map<string, number>()
  let savingArtwork = false

  // Backfill older downloaded records in every workspace view, not only
  // while the Downloads panel is mounted. At most one request at a time.
  async function recoverMetadata(items: DownloadItem[]) {
    if (recovering || disposed || Date.now() < recoverAfter) return
    const item = items.find(item => !attempted.has(item.recording_id) && (downloadDiscoveryId(item) || item.recovery_query)
      && (!item.artist || !item.discovery_artist_id || !item.album || !item.discovery_album_id || item.artist_artwork_url === null))
    if (!item) return
    const id = downloadDiscoveryId(item)
    attempted.add(item.recording_id)
    recovering = true
    try {
      if (id) await discoverCatalog({ scope: 'recording', id, offset: 0 })
      else if (item.recovery_query) await discoverCatalog({ scope: 'recording', q: item.recovery_query })
      if (!disposed) await refresh()
    } catch {
      // Do not walk the whole library during a provider outage.
      attempted.delete(item.recording_id)
      recoverAfter = Date.now() + 60_000
    } finally {
      recovering = false
    }
  }

  // Backfill independently of the visible page. Native commands resolve the
  // registered audio path, reuse local images, and write missing sidecars.
  async function recoverArtwork(items: DownloadItem[]) {
    if (disposed || savingArtwork) return
    const key = (item: DownloadItem) => JSON.stringify([item.recording_id, item.artwork_key, item.artist_artwork_url])
    const item = items.find(item => (item.artwork_key || item.artist_artwork_url) && (artworkAttempted.get(key(item)) ?? 0) <= Date.now())
    if (!item) return
    const attemptKey = key(item)
    artworkAttempted.set(attemptKey, Date.now() + 300_000)
    savingArtwork = true
    try {
      const cover = item.artwork_key?.startsWith('https://')
        ? await readDiscoveryArtwork(item.artwork_key)
        : item.artwork_key ? await readCatalogArtwork('recording', item.recording_id) : true
      const artist = !disposed && item.artist_artwork_url ? await readDiscoveryArtwork(item.artist_artwork_url) : true
      if (cover && artist) artworkAttempted.set(attemptKey, Number.POSITIVE_INFINITY)
    } catch {
      // Retry after a cooldown; image failure must not invalidate an audio download.
    } finally {
      savingArtwork = false
    }
  }

  async function refresh() {
    if (inventoryInFlight || disposed) return
    inventoryInFlight = true
    const request = ++revision
    try {
      const items = await readDownloads()
      if (!disposed && request === revision && Array.isArray(items)) {
        lastInventory = Date.now()
        downloadItems.value = items
        downloadedIds.value = new Set(items.map(item => item.recording_id))
        void recoverMetadata(items)
        void recoverArtwork(items)
      }
    } catch {
      // Retain the last successful inventory if the profile is temporarily unavailable.
    } finally {
      inventoryInFlight = false
      if (!disposed && request !== revision) void refresh()
    }
  }

  async function poll() {
    if (polling || disposed) return
    polling = true
    try {
      const [next, queue, stamp] = await Promise.all([
        readDownloadStatus().catch(() => undefined),
        readDownloadQueue().catch(() => undefined),
        readDownloadInventoryRevision().catch(() => undefined),
      ])
      if (!disposed) {
        const previous = status.value
        if (next !== undefined) status.value = next
        const committed = next?.phase === 'ready' && (previous?.phase !== 'ready' || previous.recording_id !== next.recording_id)
        const changed = typeof stamp === 'string' && stamp !== inventoryStamp
        if (typeof stamp === 'string') inventoryStamp = stamp
        if (committed || changed) {
          revision++
          lastInventory = 0
        }
        if (Array.isArray(queue)) {
          queuedDownloads.value = queue
          queuedIds.value = new Set(queue.flatMap(item => isPendingDownload(item) && item.recording_id ? [item.recording_id] : []))
        }
        if (committed || changed || typeof stamp !== 'string' || !lastInventory || Date.now() - lastInventory >= inventoryInterval) void refresh()
        else void recoverArtwork(downloadItems.value)
      }
    } catch {
      // The download command reports its own failure.
    } finally {
      polling = false
    }
  }

  function start() {
    void refresh()
    void poll()
    timer = setInterval(poll, 2000)
  }

  function complete(id: string) {
    // Invalidate any inventory request that began before the native commit.
    revision++
    downloadedIds.value = new Set([...downloadedIds.value, id])
    void refresh()
  }

  function removed(id: string) {
    revision++
    downloadedIds.value = new Set([...downloadedIds.value].filter(value => value !== id))
    downloadItems.value = downloadItems.value.filter(item => item.recording_id !== id)
    queuedIds.value = new Set([...queuedIds.value].filter(value => value !== id))
    void refresh()
  }

  onUnmounted(() => {
    disposed = true
    revision++
    clearInterval(timer)
  })

  return { downloadedIds, downloadItems, queuedDownloads, manualId, pendingIds, downloading, start, complete, removed, refresh }
}
