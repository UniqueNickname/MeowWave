import type { InjectionKey } from 'vue'
import type { DownloadItem, DownloadStatus } from '../../../shared/platform'
import type { DownloadInventorySnapshot, QueuedDownload } from '../../../shared/platform/downloads'
import { computed, inject, onScopeDispose, provide, ref, shallowRef, watch } from 'vue'
import { downloadDiscoveryId } from '../../../entities/playback-queue'
import { discoverCatalog, readDownloadStatus } from '../../../shared/platform'
import { isPendingDownload, readDownloadInventorySnapshot, readDownloadQueue } from '../../../shared/platform/downloads'
import { PRIORITY_DOWNLOAD_LIMIT, usePriorityDownloadPresence } from './usePriorityDownloadPresence'

const STABLE_RECONCILE_MS = 30_000
const ACTIVE_PHASES = new Set(['resolving', 'waiting', 'downloading', 'verifying', 'committing'])

/** Single owner of the download registry, job status and presence for a workspace profile. */
export function useDownloadInventory(profile = () => '') {
  const registry = shallowRef<DownloadItem[]>([])
  const recent = shallowRef<DownloadInventorySnapshot>()
  const observed = shallowRef<DownloadItem[]>([])
  const listed = computed(() => {
    const window = recent.value
    if (!window?.items) return registry.value
    if (window.preview_total === window.items.length) return window.items
    const ids = new Set(window.items.map(item => item.recording_id))
    return [...window.items, ...registry.value.filter(item => !ids.has(item.recording_id))]
  })
  const listedById = computed(() => new Map(listed.value.map(item => [item.recording_id, item])))
  const listedAssets = computed(() => new Map(listed.value.map(item => [item.recording_id, item.asset_id])))
  const items = computed(() => {
    if (!observed.value.length) return listed.value
    const missing = new Map(observed.value.map(item => [item.recording_id, item]))
    for (const item of listed.value) {
      if (missing.get(item.recording_id)?.asset_id === item.asset_id) missing.delete(item.recording_id)
    }
    if (!missing.size) return listed.value
    return [...missing.values(), ...listed.value.filter(item => !missing.has(item.recording_id))]
      .sort((left, right) => (right.saved_at ?? 0) - (left.saved_at ?? 0) || left.recording_id.localeCompare(right.recording_id))
  })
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
  const verified = ref(false)
  const checked = computed(() => verified.value && !recent.value && !observed.value.length)
  const unavailable = shallowRef<ReadonlySet<string> | undefined>()
  let started = false
  const priority = usePriorityDownloadPresence(() => started, (rows, checkedIds) => {
    const known = listedAssets.value
    const additions = rows.filter(item => !known.has(item.recording_id) || known.get(item.recording_id) !== item.asset_id)
    const previous = observed.value.filter(item => !checkedIds.has(item.recording_id)
      && (!known.has(item.recording_id) || known.get(item.recording_id) !== item.asset_id))
    if (!additions.length && !observed.value.length) return
    observed.value = [...additions, ...previous].slice(0, PRIORITY_DOWNLOAD_LIMIT)
  })
  const downloadItems = computed(() => {
    const missing = unavailable.value
    const full = checked.value && missing ? registry.value.filter(item => !missing.has(item.recording_id)) : []
    if (!priority.checked.value.size) return full
    const visible = priority.available.value.map((item) => {
      const current = listedById.value.get(item.recording_id)
      return item.asset_id && current?.asset_id === item.asset_id && current.file_details?.audio && !item.file_details?.audio
        ? { ...item, file_details: current.file_details }
        : item
    })
    return [...full.filter(item => !priority.checked.value.has(item.recording_id)), ...visible]
  })
  const downloadsById = computed(() => new Map(downloadItems.value.map(item => [item.recording_id, item] as const)))
  const downloadedIds = computed(() => new Set(downloadsById.value.keys()))
  function availability(id: string) {
    if (downloadedIds.value.has(id)) return 'ready'
    if (priority.checked.value.has(id) || (checked.value && unavailable.value?.has(id))) return 'missing'
    return 'checking'
  }
  const queuedIds = computed(() => queuedDownloads.value.flatMap(item => isPendingDownload(item) && item.recording_id ? [item.recording_id] : []))
  const activeDownloadId = computed(() => manualId.value ?? (status.value && ACTIVE_PHASES.has(status.value.phase) ? status.value.recording_id : undefined))
  const downloading = computed(() => Boolean(activeDownloadId.value))
  const transferBusy = computed(() => Boolean(manualId.value || (activeDownloadId.value && !status.value?.deferred)))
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
  let recentFlight: Promise<void> | undefined
  let registryVersion = 0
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
    registry.value = []
    recent.value = undefined
    observed.value = []
    priority.forget()
    verified.value = false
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
        verified.value = true
        lastPresence = Date.now()
      } else {
        verified.value = false
      }
    }).catch(() => {
      if (valid()) verified.value = false
    }).finally(() => { presenceFlight = undefined })
  }

  // A revision-gated, indexed look at recent rows must not wait behind
  // metadata assembly for the whole archive.
  function refreshRecent() {
    if (!loaded.value || disposed) return undefined
    if (recentFlight) return recentFlight
    const token = epoch
    const mutation = inventoryEpoch
    const version = registryVersion
    recentFlight = readDownloadInventorySnapshot(recent.value?.revision ?? stamp, false, true).then((next) => {
      if (disposed || token !== epoch || mutation !== inventoryEpoch || version !== registryVersion
        || !Array.isArray(next.items) || next.revision === stamp) return
      const previous = items.value
      recent.value = next
      priority.reconcileRegistry(previous, items.value)
    }).catch(() => {
      // The independently retried full registry remains authoritative.
    }).finally(() => { recentFlight = undefined })
    return recentFlight
  }

  function refresh(forcePresence = false): Promise<void> {
    if (disposed) return Promise.resolve()
    if (forcePresence) {
      lastPresence = 0
      verified.value = false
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
            registry.value = preview.items
            previewTotal.value = preview.preview_total
            loaded.value = true
          }
        }
        const recentAtStart = recent.value
        const observedAtStart = new Set(observed.value)
        const next = await readDownloadInventorySnapshot(stamp)
        if (!current()) return
        if (Array.isArray(next.items)) {
          const previous = items.value
          registry.value = next.items
          if (next.revision !== stamp) {
            registryVersion++
            if (recent.value === recentAtStart || recent.value?.revision === next.revision) recent.value = undefined
            if (observed.value.length) observed.value = observed.value.filter(item => !observedAtStart.has(item))
          }
          priority.reconcileRegistry(previous, items.value)
          recoverable = next.items.filter(item => (downloadDiscoveryId(item) || item.recovery_query)
            && (!item.artist || !item.discovery_artist_id || !item.album || !item.discovery_album_id || item.artist_artwork_url === null))
          recoverIndex = 0
          loaded.value = true
          listComplete.value = true
          previewTotal.value = undefined
          if (stamp !== next.revision) {
            verified.value = false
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
          verified.value = false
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
    const current = inventoryFlight
    const window = current && refreshRecent()
    if (window) await Promise.race([current, window])
    else await current
    if (!disposed && generation === epoch && !inventoryFlight) await refresh()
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
        // The native queue reconciles already verified files and clears
        // obsolete failures. Read status afterwards, never publish a failure
        // snapshot taken before that reconciliation.
        const [queue] = await Promise.allSettled([readDownloadQueue()])
        if (disposed || generation !== epoch || token !== jobEpoch) return
        const [next] = await Promise.allSettled([readDownloadStatus()])
        if (disposed || generation !== epoch || token !== jobEpoch) return
        const previous = status.value
        if (next.status === 'fulfilled') status.value = next.value
        jobsError.value = next.status === 'rejected' || queue.status === 'rejected'
        const commit = status.value
        const ready = commit?.phase === 'ready' && (previous?.phase !== 'ready' || previous.recording_id !== commit.recording_id)
        if (ready) priority.refresh(true)
        if (queue.status === 'fulfilled' && Array.isArray(queue.value)) {
          const remaining = new Set(queue.value.map(row => row.operation_id))
          const ended = queuedDownloads.value.some(row => !remaining.has(row.operation_id)
            && (!row.recording_id || !downloadedIds.value.has(row.recording_id)))
          // Queue disappearance is not proof of a file. Publish the native
          // queue immediately, then independently refresh file availability.
          queuedDownloads.value = queue.value
          if (ended) {
            priority.refresh(true)
            void refreshAfterCommit(generation)
          }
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

  function acknowledge(row: QueuedDownload, replaceLocalFile = true) {
    jobEpoch++
    queuedDownloads.value = [row, ...queuedDownloads.value.filter(item => item.operation_id !== row.operation_id
      && (!replaceLocalFile || !row.source_key?.startsWith('local-file') || !item.source_key?.startsWith('local-file')
        || !(row.recording_id && item.recording_id === row.recording_id || row.discovery_id && item.discovery_id === row.discovery_id)))]
    void refreshJobs()
  }

  function poll() {
    if (inventoryFlight) void refreshRecent()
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
    registry.value = registry.value.filter(item => item.recording_id !== id)
    observed.value = observed.value.filter(item => item.recording_id !== id)
    if (recent.value?.items?.some(item => item.recording_id === id)) {
      const count = recent.value.preview_total
      recent.value = { ...recent.value, items: recent.value.items.filter(item => item.recording_id !== id),
        preview_total: count === undefined ? undefined : count - 1 }
    }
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
    items, downloadedIds, downloadItems, downloadsById, queuedDownloads, status, manualId, pendingIds, downloading, transferBusy,
    loaded, listComplete, previewTotal, checked, refreshing, error, jobsError, unavailable, savedPage, queuePage, collectionsPage, start, complete, removed, refresh, refreshJobs, acknowledge, priority: priority.register, availability,
  }
}

type DownloadInventory = ReturnType<typeof useDownloadInventory>
const key: InjectionKey<DownloadInventory> = Symbol('download-inventory')

export function provideDownloadInventory(profile: () => string) {
  const inventory = useDownloadInventory(profile)
  provide(key, inventory)
  return inventory
}

/** A row may be rendered outside a signed-in workspace (preview/test). */
export function useDownloadAudioForRow() {
  const inventory = inject(key, undefined)
  return (id?: string) => id ? inventory?.downloadsById.value.get(id)?.file_details?.audio : undefined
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
