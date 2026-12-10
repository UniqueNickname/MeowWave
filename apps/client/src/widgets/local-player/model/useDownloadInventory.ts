import type { DownloadStatus } from '../../../shared/platform'
import { computed, onUnmounted, ref, shallowRef } from 'vue'
import { readDownloads, readDownloadStatus } from '../../../shared/platform'

const activePhases = new Set(['resolving', 'downloading', 'verifying', 'committing'])

/** The native profile registry, not server-side availability or last job status. */
export function useDownloadInventory() {
  const downloadedIds = shallowRef<ReadonlySet<string>>(new Set())
  const status = ref<DownloadStatus | null>(null)
  const manualId = ref<string>()
  const activeDownloadId = computed(() => manualId.value ?? (status.value && activePhases.has(status.value.phase) ? status.value.recording_id : undefined))
  const downloading = computed(() => Boolean(activeDownloadId.value))
  let revision = 0
  let disposed = false
  let timer: ReturnType<typeof setInterval> | undefined
  let polling = false

  async function refresh() {
    const request = ++revision
    try {
      const items = await readDownloads()
      if (!disposed && request === revision && Array.isArray(items)) {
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
      const next = await readDownloadStatus()
      if (!disposed) status.value = next ?? null
    } catch {
      // The download command reports its own failure.
    } finally {
      polling = false
    }
    await refresh()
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

  onUnmounted(() => {
    disposed = true
    revision++
    clearInterval(timer)
  })

  return { downloadedIds, manualId, activeDownloadId, downloading, start, complete, refresh }
}
