import type { InjectionKey } from 'vue'
import type { CatalogTrack, DiscoveryTrack, DownloadItem } from '../../../shared/platform'
import type { QueuedDownload } from '../../../shared/platform/downloads'
import { computed, inject, onScopeDispose, provide, reactive, shallowReactive, watch } from 'vue'
import { enforceCollectionSize, walkPages } from '../../../shared/collections'
import { cancelAllDownloads, discardDownload, isDownloadSourceError, isPendingDownload, isStorageDownloadWaiting, readDownloadQueue, requestStorageDownloads, startDownload } from '../../../shared/platform/downloads'
import { submitDiscoveryAction, submitManualYoutubeDownload } from './submitDiscoveryAction'

type Track = { kind: 'catalog'; track: CatalogTrack; album?: string } | { kind: 'discovery'; track: DiscoveryTrack }
type Job = Track & {
  phase: 'queued' | 'resolving' | 'syncing' | 'committing' | 'retry'
  error: string | null
  source?: string
  youtubeId?: string
  ignoreDuration?: boolean
  observed?: boolean
  tried: string[]
  owners: Set<string>
}

interface CollectionRequest { id: string; title: string }

const youtubeIdPattern = /^[\w-]{11}$/

const albumQueueKey: InjectionKey<ReturnType<typeof provideAlbumDownloadQueue>> = Symbol('album-download-queue')

export function failedDiscoverySources(track: DiscoveryTrack, native: readonly QueuedDownload[]) {
  return native.flatMap(row => row.discovery_id === track.id && row.recording_id
    && row.source_key && isDownloadSourceError(row.error) ? [row.source_key] : [])
}

function jobId(item: Track) {
  return `album:${item.kind}:${item.track.id}`
}

export function provideAlbumDownloadQueue(
  profile: () => string,
  native: () => readonly QueuedDownload[],
  downloads: () => readonly DownloadItem[],
  transferBusy: () => boolean,
  onCatalogComplete?: (track: CatalogTrack, manual: boolean) => Promise<void> | void,
) {
  const jobs = reactive(new Map<string, Job>())
  const collections = reactive(new Map<string, CollectionRequest>())
  const fetching = shallowReactive(new Map<string, AbortController>())
  const submissions = new Set<Promise<unknown>>()
  function trackSubmission<T>(request: Promise<T>): Promise<T> {
    submissions.add(request)
    return request.finally(() => submissions.delete(request))
  }
  let generation = 0
  let running = false
  let busyRetry: ReturnType<typeof setTimeout> | undefined

  function reset() {
    generation++
    jobs.clear()
    collections.clear()
    for (const request of fetching.values()) request.abort()
    fetching.clear()
    clearTimeout(busyRetry)
    busyRetry = undefined
  }
  async function cancelAll() {
    const pending = [...submissions]
    const owner = profile()
    reset()
    const attempt = generation
    await cancelAllDownloads()
    // The workspace outlives the download page. Drain accepted operations
    // before retiring late intents, but never perform the second sweep for
    // a different account/session after a reset.
    await Promise.allSettled(pending)
    if (pending.length && generation === attempt && profile() === owner) await cancelAllDownloads()
  }
  watch(profile, reset, { flush: 'sync' })
  onScopeDispose(reset)

  function ready(item: Track) {
    return downloads().some(row => item.kind === 'catalog' ? row.recording_id === item.track.id
      : row.discovery_track_id === item.track.id || row.identity_keys?.includes(`discovery:${item.track.id}`))
  }

  function sameTrack(item: Track, row: QueuedDownload) {
    return item.kind === 'catalog' ? row.recording_id === item.track.id : row.discovery_id === item.track.id
  }

  function enqueue(entries: Track[], owner: string) {
    for (const entry of entries) {
      const id = jobId(entry)
      if (ready(entry)) continue
      const prior = jobs.get(id)
      if (prior) {
        prior.owners.add(owner)
        if (prior.phase === 'retry') {
          prior.phase = 'queued'
          prior.error = null
          prior.tried = []
          prior.youtubeId = undefined
          prior.ignoreDuration = false
        }
        continue
      }
      // Keep this independent request even while a native reason owns the transfer.
      jobs.set(id, { ...entry, phase: 'queued', error: null, tried: [], owners: new Set([owner]) })
    }
    void run()
  }

  function enqueueTrack(entry: Track) {
    enqueue([entry], `manual:${jobId(entry)}`)
  }

  function canChooseManualSource(entry: Track) {
    return !ready(entry) && !pending(entry)
      && !native().some(row => sameTrack(entry, row) && isPendingDownload(row))
  }

  function enqueueManualYoutube(entry: Track, youtubeId: string, ignoreDuration = false) {
    if (!youtubeIdPattern.test(youtubeId) || !canChooseManualSource(entry)) return false
    const id = jobId(entry)
    const owners = new Set(jobs.get(id)?.owners ?? [])
    owners.add(`manual:${id}`)
    jobs.set(id, { ...entry, phase: 'queued', error: null, tried: [], owners, youtubeId, ignoreDuration })
    void run()
    return true
  }

  async function enqueuePages<Cursor extends string | number>(
    entries: Track[],
    cursor: Cursor | null,
    load: (cursor: Cursor, signal: AbortSignal) => Promise<{ entries: Track[]; next: Cursor | null }>,
    unavailable: (reason?: unknown) => void,
    collection: CollectionRequest,
  ) {
    const attempt = generation
    if (fetching.has(collection.id)) return
    const request = new AbortController()
    collections.set(collection.id, collection)
    fetching.set(collection.id, request)
    const current = () => attempt === generation && fetching.get(collection.id) === request
    const tracks = new Set<string>()
    async function addPage(page: Track[]) {
      const unique = page.filter((entry) => {
        const key = jobId(entry)
        if (tracks.has(key)) return false
        tracks.add(key)
        return true
      })
      enforceCollectionSize(tracks.size)
      const catalogIds = unique.flatMap(entry => entry.kind === 'catalog' ? [entry.track.id] : [])
      for (let i = 0; i < catalogIds.length && current(); i += 500)
        await trackSubmission(requestStorageDownloads(catalogIds.slice(i, i + 500)))
      if (current()) enqueue(unique, collection.id)
    }
    try {
      await addPage(entries)
      if (cursor !== null) {
        await walkPages<Cursor | null>(cursor, async (next, signal) => {
          if (next === null) return null
          const page = await load(next, signal)
          if (!current() || signal.aborted) return null
          await addPage(page.entries)
          return page.next
        }, { active: current, signal: request.signal, repeatedMessage: 'Repeated album page' })
      }
    } catch (reason) {
      if (current()) unavailable(reason)
    } finally {
      if (current()) fetching.delete(collection.id)
    }
  }

  async function run() {
    if (running || busyRetry) return
    const next = [...jobs].find(([, job]) => job.phase === 'queued' && (ready(job)
      || !native().some(row => sameTrack(job, row) && isPendingDownload(row))))
    if (!next) return
    const [id, job] = next
    if (job.kind === 'catalog' && transferBusy()) return
    const attempt = generation
    const current = () => attempt === generation && jobs.get(id) === job
    running = true
    job.phase = 'resolving'
    try {
      if (ready(job)) {
        jobs.delete(id)
      } else if (job.kind === 'catalog') {
        await trackSubmission(startDownload(job.track.id, job.youtubeId, job.ignoreDuration))
        if (current()) {
          job.phase = 'committing'
          const settle = () => { if (current()) jobs.delete(id) }
          void Promise.resolve(onCatalogComplete?.(job.track, job.owners.has(`manual:${id}`))).then(settle, settle)
        }
      } else {
        const excluded = new Set([...job.tried, ...failedDiscoverySources(job.track, native())])
        const source = job.youtubeId
          ? await trackSubmission(submitManualYoutubeDownload(job.track, job.youtubeId, job.ignoreDuration))
          : await trackSubmission(submitDiscoveryAction(job.track, 'download', current, excluded))
        if (!current()) return
        if (!source) {
          if (!job.owners.size) jobs.delete(id)
          else {
            job.error = 'EXTERNAL_SOURCE_MISSING'
            job.phase = 'retry'
          }
          return
        }
        job.tried.push(source)
        job.source = source
        job.observed = false
        job.phase = 'syncing'
      }
    } catch (reason) {
      if (!current()) return
      if (!job.owners.size) {
        jobs.delete(id)
      } else if (isStorageDownloadWaiting(reason)) {
        // The native command accepted the shared request but released its local slot.
        job.source = job.youtubeId ? `external:youtube:${job.youtubeId}` : 'storage'
        job.observed = false
        job.error = null
        job.phase = 'syncing'
      } else if (reason === 'DOWNLOAD_BUSY') {
        job.phase = 'queued'
        busyRetry = setTimeout(() => {
          busyRetry = undefined
          void run()
        }, 1500)
      } else if (reason === 'DOWNLOAD_CANCELED') {
        jobs.delete(id)
      } else {
        job.error = reason instanceof Error && ['DOWNLOAD_IDENTITY_MISMATCH', 'DOWNLOAD_SOURCE_REVIEW_REQUIRED', 'EXTERNAL_PROVIDER_AUTHENTICATION_REQUIRED', 'MONOCHROME_AUTH_REQUIRED'].includes(reason.message) ? reason.message
          : job.youtubeId && reason === 'VALIDATION_FAILED' ? 'DOWNLOAD_IDENTITY_MISMATCH'
          : job.youtubeId && reason === 'SERVICE_UNAVAILABLE' ? 'EXTERNAL_PROVIDER_UNAVAILABLE'
            : typeof reason === 'string' ? reason : 'EXTERNAL_AUDIO_UNAVAILABLE'
        job.phase = 'retry'
      }
    } finally {
      running = false
      void run()
    }
  }

  watch([native, downloads, transferBusy], () => {
    for (const [id, job] of jobs) {
      if (job.phase !== 'resolving' && ready(job)) {
        jobs.delete(id)
        continue
      }
      if (job.phase === 'retry') {
        const accepted = native().find(row => sameTrack(job, row) && isPendingDownload(row))
        if (accepted) {
          // A newer accepted native transfer supersedes the earlier local
          // failure. Follow this durable operation rather than retrying it.
          job.phase = 'syncing'
          job.source = accepted.source_key ?? undefined
          job.observed = true
          job.error = null
        }
      }
      if (job.phase !== 'syncing') continue
      if (native().some(row => sameTrack(job, row) && row.source_key?.startsWith('local-file'))) continue
      const row = native().find(row => sameTrack(job, row) && (row.source_key ?? undefined) === job.source)
      if (!row && job.observed) {
        jobs.delete(id)
      } else if (row && isPendingDownload(row)) {
        job.observed = true
      } else if (job.owners.size && !job.youtubeId && job.source !== 'storage' && isDownloadSourceError(row?.error) && job.tried.length === 1) {
        job.phase = 'queued'
      } else if (row?.error) {
        jobs.delete(id)
      }
    }
    void run()
  })

  const rows = computed<QueuedDownload[]>(() => Array.from(jobs, ([operation_id, job]) => ({
    operation_id,
    title: job.track.title,
    artist: job.kind === 'discovery' ? job.track.artist.name : job.track.artists.map(artist => artist.name).join(', '),
    album: job.kind === 'discovery' ? job.track.album?.title : job.album,
    artwork_key: job.kind === 'discovery' ? job.track.album?.artwork : undefined,
    discovery_id: job.kind === 'discovery' ? job.track.id : null,
    recording_id: job.kind === 'catalog' ? job.track.id : null,
    phase: job.phase,
    error: job.error,
    duration_ms: job.track.duration_ms,
    source_key: job.youtubeId ? `external:youtube:${job.youtubeId}` : job.source,
  })))

  function pending(entry: Track) {
    const job = jobs.get(jobId(entry))
    return Boolean(job && job.phase !== 'retry')
  }

  function retry(id: string) {
    const job = jobs.get(id)
    if (!job || job.phase !== 'retry') return
    job.phase = 'queued'
    job.error = null
    job.tried = []
    job.youtubeId = undefined
    job.ignoreDuration = false
    void run()
  }

  function matchingJob(row: QueuedDownload) {
    return jobs.get(row.operation_id) ?? [...jobs.values()].find(job => sameTrack(job, row))
  }

  function canRetryYoutube(row: QueuedDownload) {
    if (row.phase !== 'retry' || (!row.source_key?.startsWith('local-file') && !isDownloadSourceError(row.error))) return false
    const job = matchingJob(row)
    return job ? job.phase === 'retry' || (Boolean(row.source_key?.startsWith('local-file')) && job.phase === 'syncing') : Boolean(row.recording_id)
  }

  function retryYoutube(row: QueuedDownload, youtubeId: string, ignoreDuration = false) {
    if (!youtubeIdPattern.test(youtubeId) || !canRetryYoutube(row)) return false
    let job = matchingJob(row)
    if (!job) {
      if (!row.recording_id) return false
      const entry: Track = { kind: 'catalog', track: {
        id: row.recording_id, title: row.title, artists: [], version_kind: 'unknown', duration_ms: row.duration_ms ?? undefined,
      }, album: row.album ?? undefined }
      const id = jobId(entry)
      jobs.set(id, { ...entry, phase: 'retry', error: row.error, tried: [], owners: new Set([`manual:${id}`]) })
      job = jobs.get(id)!
    }
    job.youtubeId = youtubeId
    job.ignoreDuration = ignoreDuration
    job.phase = 'queued'
    job.error = null
    job.tried = []
    void run()
    return true
  }

  function cancelCollection(id: string) {
    fetching.get(id)?.abort()
    fetching.delete(id)
    collections.delete(id)
    for (const [key, job] of jobs) {
      if (!job.owners.delete(id) || job.owners.size) continue
      // An accepted native transfer or registration may already have another
      // reason outside this queue. Stop remaining local tasks, not that transfer.
      if (job.phase === 'queued' || job.phase === 'retry') jobs.delete(key)
    }
  }

  const collectionRows = computed(() => Array.from(collections.values(), collection => ({
    ...collection,
    fetching: fetching.has(collection.id),
    count: Array.from(jobs.values()).filter(job => job.owners.has(collection.id)).length,
  })).filter(collection => collection.fetching || collection.count > 0))

  function active(id: string) {
    return collectionRows.value.some(collection => collection.id === id)
  }

  watch(collectionRows, rows => {
    const activeIds = new Set(rows.map(row => row.id))
    for (const id of collections.keys()) {
      if (!activeIds.has(id)) collections.delete(id)
    }
  })

  async function discard(id: string) {
    const job = jobs.get(id)
    if (!job || job.phase === 'resolving' || job.phase === 'committing') return false
    const attempt = generation
    if (job.phase === 'syncing') {
      const queued = await readDownloadQueue()
      if (attempt !== generation || jobs.get(id) !== job) return false
      const row = queued.find(row => sameTrack(job, row) && (row.source_key ?? undefined) === job.source)
      if (!row || !await discardDownload(row.operation_id)) return false
    }
    if (attempt !== generation || jobs.get(id) !== job) return false
    jobs.delete(id)
    return true
  }

  const activeCatalogId = computed(() => [...jobs.values()].find(job => job.kind === 'catalog' && job.phase === 'resolving')?.track.id)
  const queue = { enqueueTrack, canChooseManualSource, enqueueManualYoutube, enqueuePages, pending, retry, canRetryYoutube, retryYoutube, discard, rows, active, cancelCollection, cancelAll, collectionRows, activeCatalogId }
  provide(albumQueueKey, queue)
  return queue
}

export function useAlbumDownloadQueue() {
  return inject(albumQueueKey)
}
