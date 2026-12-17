import type { InjectionKey } from 'vue'
import type { DownloadItem, DownloadStatus } from '../../../shared/platform'
import type { QueuedDownload } from '../../../shared/platform/downloads'
import { computed, inject, onScopeDispose, provide, ref, shallowRef, watch } from 'vue'
import { downloadDiscoveryId } from '../../../entities/playback-queue'
import { discoverCatalog, readDownloadStatus } from '../../../shared/platform'
import { isPendingDownload, readDownloadInventorySnapshot, readDownloadQueue } from '../../../shared/platform/downloads'
import { usePriorityDownloadPresence } from './usePriorityDownloadPresence'

const STABLE_RECONCILE_MS = 30_000
const ACTIVE_PHASES = new Set(['resolving', 'downloading', 'verifying', 'committing'])

/** Single owner of the download registry, job status and presence for a workspace profile. */
export function useDownloadInventory(profile = () => '') {
  const items = shallowRef<DownloadItem[]>([])
  const queuedDownloads = shallowRef<QueuedDownload[]>([])
  const status = shallowRef<DownloadStatus | null>(null)
  const manualId = ref<string>()
  const savedPage = ref(0)
  const queuePage = ref(0)
  const collectionsPage = ref(0)
  const loaded = ref(false)
  const listComplete = ref(false)
  const previewTotal = ref<number>()
  const refreshing = ref(false)
  const error = ref(false)
  const jobsError = ref(false)
  const checked = ref(false)
  const unavailable = shallowRef<ReadonlySet<string> | undefined>()
  let started = false
  const priority = usePriorityDownloadPresence(() => started)
  const downloadItems = computed(() => {
    const missing = unavailable.value
    const full = checked.value && missing ? items.value.filter(item => !missing.has(item.recording_id)) : []
    if (!priority.checked.value.size) return full
    return [...full.filter(item => !priority.checked.value.has(item.recording_id)), ...priority.available.value]
  })
  const downloadedIds = computed(() => new Set(downloadItems.value.map(item => item.recording_id)))
  const queuedIds = computed(() => queuedDownloads.value.flatMap(item => isPendingDownload(item) && item.recording_id ? [item.recording_id] : []))
  const activeDownloadId = computed(() => manualId.value ?? (status.value && ACTIVE_PHASES.has(status.value.phase) ? status.value.recording_id : undefined))
  const downloading = computed(() => Boolean(activeDownloadId.value))
  const pendingIds = computed(() => new Set([...queuedIds.value, ...(activeDownloadId.value ? [activeDownloadId.value] : [])]))

  let disposed = false
  let timer: ReturnType<typeof setInterval> | undefined
  let epoch = 0
  let jobEpoch = 0
  let inventoryEpoch = 0
  let stamp: string | undefined
  let lastPresence = 0
  let inventoryFlight: Promise<void> | undefined
  let inventoryPending = false
  let presenceFlight: Promise<void> | undefined
  let jobsFlight: Promise<void> | undefined
  let jobsPending = false
  let attempted = new Set<string>()
  let recovering = false
  let recoverable: DownloadItem[] = []
  let recoverIndex = 0

  watch(profile, () => {
    epoch++
    jobEpoch++
    stamp = undefined
    lastPresence = 0
    items.value = []
    priority.forget()
    checked.value = false
    unavailable.value = undefined
    queuedDownloads.value = []
    status.value = null
    manualId.value = undefined
    savedPage.value = queuePage.value = collectionsPage.value = 0
    loaded.value = false
    listComplete.value = false
    previewTotal.value = undefined
    error.value = false
    jobsError.value = false
    attempted = new Set()
    recoverable = []
    recoverIndex = 0
    if (timer) poll()
  }, { flush: 'sync' })

  function recoverMetadata(token: number) {
    if (recovering || disposed || !navigator.onLine) return
    while (recoverIndex < recoverable.length && attempted.has(recoverable[recoverIndex]!.recording_id)) {
      recoverIndex++
    }
    const item = recoverable[recoverIndex]
    if (!item) return
    recoverIndex++
    const id = downloadDiscoveryId(item)
    const query = item.recovery_query
    if (!id && !query) return
    attempted.add(item.recording_id)
    recovering = true
    const read = id ? discoverCatalog({ scope: 'recording', id, offset: 0 }) : discoverCatalog({ scope: 'recording', q: query ?? undefined })
    void read.then(() => {
      if (!disposed && token === epoch) void refresh()
    }).catch(() => {}).finally(() => { recovering = false })
  }

  function reconcilePresence() {
    const revision = stamp
    if (presenceFlight || !revision || (lastPresence && Date.now() - lastPresence < STABLE_RECONCILE_MS)) return
    const currentProfile = epoch
    const mutation = inventoryEpoch
    const valid = () => currentProfile === epoch && mutation === inventoryEpoch && revision === stamp && !disposed
    presenceFlight = readDownloadInventorySnapshot(revision, true).then((confirmed) => {
      if (!valid()) return
      if (confirmed.revision === revision && Array.isArray(confirmed.unavailable_ids)) {
        unavailable.value = new Set(confirmed.unavailable_ids)
        checked.value = true
        lastPresence = Date.now()
      } else {
        checked.value = false
      }
    }).catch(() => {
      if (valid()) checked.value = false
    }).finally(() => { presenceFlight = undefined })
  }

  function refresh(forcePresence = false): Promise<void> {
    if (disposed) return Promise.resolve()
    if (forcePresence) {
      lastPresence = 0
      checked.value = false
    }
    if (inventoryFlight) {
      if (forcePresence) inventoryPending = true
      return inventoryFlight
    }
    const token = epoch
    const mutation = inventoryEpoch
    const current = () => !disposed && token === epoch && mutation === inventoryEpoch
    refreshing.value = true
    const task = (async () => {
      try {
        if (!loaded.value) {
          const preview = await readDownloadInventorySnapshot(undefined, false, true)
          if (!current()) return
          if (Array.isArray(preview.items)) {
            items.value = preview.items
            previewTotal.value = preview.preview_total
            loaded.value = true
          }
        }
        const next = await readDownloadInventorySnapshot(stamp)
        if (!current()) return
        if (Array.isArray(next.items)) {
          const previous = items.value
          items.value = next.items
          priority.reconcileRegistry(previous, next.items)
          recoverable = next.items.filter(item => (downloadDiscoveryId(item) || item.recovery_query)
            && (!item.artist || !item.discovery_artist_id || !item.album || !item.discovery_album_id || item.artist_artwork_url === null))
          recoverIndex = 0
          loaded.value = true
          listComplete.value = true
          previewTotal.value = undefined
          if (stamp !== next.revision) {
            checked.value = false
            unavailable.value = undefined
            lastPresence = 0
          }
          stamp = next.revision
        }
        error.value = false
        reconcilePresence()
        recoverMetadata(token)
      } catch {
        if (current()) {
          checked.value = false
          error.value = true
        }
      } finally {
        inventoryFlight = undefined
        if (current()) refreshing.value = false
        if (!disposed && (inventoryPending || token !== epoch)) {
          inventoryPending = false
          void refresh()
        }
      }
    })()
    inventoryFlight = task
    return task
  }

  // Read after the committed job/queue snapshot, not from an older request
  // that may have started before the file was written.
  async function refreshAfterCommit(generation: number) {
    await inventoryFlight
    if (!disposed && generation === epoch) await refresh()
  }

  function refreshJobs(): Promise<void> {
    if (disposed) return Promise.resolve()
    if (jobsFlight) {
      jobsPending = true
      return jobsFlight
    }
    const generation = epoch
    const token = jobEpoch
    const task = (async () => {
      try {
        const [next, queue] = await Promise.allSettled([readDownloadStatus(), readDownloadQueue()])
        if (disposed || generation !== epoch || token !== jobEpoch) return
        const previous = status.value
        if (next.status === 'fulfilled') status.value = next.value
        jobsError.value = next.status === 'rejected' || queue.status === 'rejected'
        const commit = status.value
        const ready = commit?.phase === 'ready' && (previous?.phase !== 'ready' || previous.recording_id !== commit.recording_id)
        if (ready) priority.refresh(true)
        if (queue.status === 'fulfilled' && Array.isArray(queue.value)) {
          const remaining = new Set(queue.value.map(row => row.operation_id))
          const saved = new Set(items.value.map(item => item.recording_id))
          const ended = queuedDownloads.value.some(row => isPendingDownload(row) && !remaining.has(row.operation_id)
            && (!row.recording_id || !saved.has(row.recording_id)))
          if (ended) await refreshAfterCommit(generation)
          if (!disposed && generation === epoch && token === jobEpoch) queuedDownloads.value = queue.value
        }
        if (ready && !disposed && generation === epoch && token === jobEpoch) {
          void refresh()
        }
      } finally {
        jobsFlight = undefined
        if (!disposed && (jobsPending || generation !== epoch || token !== jobEpoch)) {
          jobsPending = false
          void refreshJobs()
        }
      }
    })()
    jobsFlight = task
    return task
  }

  function acknowledge(row: QueuedDownload) {
    jobEpoch++
    queuedDownloads.value = [row, ...queuedDownloads.value.filter(item =>
      !item.source_key?.startsWith('local-file') || !(row.recording_id && item.recording_id === row.recording_id
        || row.discovery_id && item.discovery_id === row.discovery_id))]
    void refreshJobs()
  }

  function poll() {
    priority.refresh()
    void refresh()
    void refreshJobs()
  }
  function start() {
    if (timer || disposed) return
    started = true
    poll()
    timer = setInterval(poll, 2000)
  }
  function complete(_id: string) {
    priority.refresh(true)
    void refreshJobs()
    return refreshAfterCommit(epoch)
  }
  function removed(id: string) {
    inventoryEpoch++
    items.value = items.value.filter(item => item.recording_id !== id)
    priority.forget(id)
    priority.refresh(true)
    void refresh(true)
    void refreshJobs()
  }
  onScopeDispose(() => {
    disposed = true
    epoch++
    clearInterval(timer)
  })
  return {
    items, downloadedIds, downloadItems, queuedDownloads, status, manualId, pendingIds, downloading,
    loaded, listComplete, previewTotal, checked, refreshing, error, jobsError, unavailable, savedPage, queuePage, collectionsPage, start, complete, removed, refresh, refreshJobs, acknowledge, priority: priority.register, priorityChecked: priority.checked,
  }
}

type DownloadInventory = ReturnType<typeof useDownloadInventory>
const key: InjectionKey<DownloadInventory> = Symbol('download-inventory')

export function provideDownloadInventory(profile: () => string) {
  const inventory = useDownloadInventory(profile)
  provide(key, inventory)
  return inventory
}

export function useProvidedDownloadInventory(): DownloadInventory {
  const inventory = inject(key)
  if (!inventory) throw new Error('Download inventory needs a profile owner')
  return inventory
}


/** Register one visible collection batch for the lifetime of its component. */
export function usePriorityDownloadRows(resolve: (registry: DownloadItem[]) => string[]) {
  const inventory = inject(key)
  if (inventory) inventory.priority(() => resolve(inventory.items.value))
}
