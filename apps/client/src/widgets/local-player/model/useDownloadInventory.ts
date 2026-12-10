import type { DownloadItem, DownloadStatus } from '../../../shared/platform'
import type { QueuedDownload } from '../../../shared/platform/downloads'
import { computed, onUnmounted, ref, shallowRef } from 'vue'
import { readDownloads, readDownloadStatus } from '../../../shared/platform'
import { readDownloadQueue } from '../../../shared/platform/downloads'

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

  async function refresh() {
    const request = ++revision
    try {
      const items = await readDownloads()
      if (!disposed && request === revision && Array.isArray(items)) {
        downloadItems.value = items
        downloadedIds.value = new Set(items.map(item => item.recording_id))
      }
    } catch {
      // Retain the last successful inventory if the profile is temporarily unavailable.
    }
  }

  async function poll() {
    if (polling || disposed) return
    polling = true
    try {
      const [next, queue] = await Promise.all([
        readDownloadStatus().catch(() => undefined),
        readDownloadQueue().catch(() => undefined),
      ])
      if (!disposed) {
        if (next !== undefined) status.value = next
        if (Array.isArray(queue)) {
          queuedDownloads.value = queue
          queuedIds.value = new Set(queue.flatMap(item => item.recording_id ? [item.recording_id] : []))
        }
        await refresh()
      }
    } catch {
      // The download command reports its own failure.
    } finally {
      polling = false
    }
  }

  function start() {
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
