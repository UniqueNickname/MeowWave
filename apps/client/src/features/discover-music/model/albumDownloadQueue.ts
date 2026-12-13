import type { InjectionKey } from 'vue'
import type { CatalogTrack, DiscoveryTrack, DownloadItem } from '../../../shared/platform'
import type { QueuedDownload } from '../../../shared/platform/downloads'
import { computed, inject, onScopeDispose, provide, reactive, watch } from 'vue'
import { discardDownload, isPendingDownload, readDownloadQueue, startDownload } from '../../../shared/platform/downloads'
import { submitDiscoveryAction } from './submitDiscoveryAction'

type Track = { kind: 'catalog'; track: CatalogTrack; album?: string } | { kind: 'discovery'; track: DiscoveryTrack }
type Job = Track & {
  phase: 'queued' | 'resolving' | 'syncing' | 'retry'
  error: string | null
  source?: string
  observed?: boolean
  tried: string[]
}

const sourceErrors = new Set([
  'EXTERNAL_SOURCE_MISSING', 'EXTERNAL_PROVIDER_UNAVAILABLE', 'EXTERNAL_AUDIO_UNAVAILABLE',
  'DOWNLOAD_IDENTITY_MISMATCH', 'AUDIO_FORMAT_UNSUPPORTED',
])
const albumQueueKey: InjectionKey<ReturnType<typeof provideAlbumDownloadQueue>> = Symbol('album-download-queue')

export function failedDiscoverySources(track: DiscoveryTrack, native: readonly QueuedDownload[]) {
  return native.flatMap(row => row.discovery_id === track.id && row.recording_id
    && row.source_key && row.error && sourceErrors.has(row.error) ? [row.source_key] : [])
}

function jobId(item: Track) {
  return `album:${item.kind}:${item.track.id}`
}

export function provideAlbumDownloadQueue(
  profile: () => string,
  native: () => readonly QueuedDownload[],
  downloads: () => readonly DownloadItem[],
  transferBusy: () => boolean,
) {
  const jobs = reactive(new Map<string, Job>())
  let generation = 0
  let running = false
  let busyRetry: ReturnType<typeof setTimeout> | undefined

  function reset() {
    generation++
    jobs.clear()
    clearTimeout(busyRetry)
    busyRetry = undefined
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

  function enqueue(entries: Track[]) {
    for (const entry of entries) {
      const id = jobId(entry)
      if (ready(entry) || native().some(row => sameTrack(entry, row) && isPendingDownload(row))) continue
      const prior = jobs.get(id)
      if (!prior || prior.phase === 'retry') jobs.set(id, { ...entry, phase: 'queued', error: null, tried: [] })
    }
    void run()
  }

  async function enqueuePages<Cursor extends string | number>(
    entries: Track[],
    cursor: Cursor | null,
    load: (cursor: Cursor) => Promise<{ entries: Track[]; next: Cursor | null }>,
    unavailable: () => void,
  ) {
    const attempt = generation
    const seen = new Set<Cursor>()
    const tracks = new Set<string>()
    function addPage(page: Track[]) {
      enqueue(page.filter((entry) => {
        const key = jobId(entry)
        if (tracks.has(key)) return false
        tracks.add(key)
        return true
      }))
    }
    addPage(entries)
    try {
      while (cursor !== null) {
        if (seen.has(cursor)) throw new Error('Repeated album page')
        seen.add(cursor)
        const page = await load(cursor)
        if (attempt !== generation) return
        addPage(page.entries)
        cursor = page.next
      }
    } catch {
      if (attempt === generation) unavailable()
    }
  }

  async function run() {
    if (running || busyRetry) return
    const next = [...jobs].find(([, job]) => job.phase === 'queued')
    if (!next) return
    const [id, job] = next
    if (job.kind === 'catalog' && transferBusy()) return
    if (native().some(row => sameTrack(job, row) && isPendingDownload(row))) {
      jobs.delete(id)
      void run()
      return
    }
    const attempt = generation
    const current = () => attempt === generation && jobs.get(id) === job
    running = true
    job.phase = 'resolving'
    try {
      if (ready(job)) {
        jobs.delete(id)
      } else if (job.kind === 'catalog') {
        await startDownload(job.track.id)
        if (current()) jobs.delete(id)
      } else {
        const excluded = new Set([...job.tried, ...failedDiscoverySources(job.track, native())])
        const source = await submitDiscoveryAction(job.track, 'download', current, excluded)
        if (!current()) return
        if (!source) {
          job.error = 'EXTERNAL_SOURCE_MISSING'
          job.phase = 'retry'
          return
        }
        job.tried.push(source)
        job.source = source
        job.observed = false
        job.phase = 'syncing'
      }
    } catch (reason) {
      if (!current()) return
      if (reason === 'DOWNLOAD_BUSY') {
        job.phase = 'queued'
        busyRetry = setTimeout(() => {
          busyRetry = undefined
          void run()
        }, 1500)
      } else if (reason === 'DOWNLOAD_CANCELED') {
        jobs.delete(id)
      } else {
        job.error = typeof reason === 'string' ? reason : 'EXTERNAL_AUDIO_UNAVAILABLE'
        job.phase = 'retry'
      }
    } finally {
      running = false
      void run()
    }
  }

  watch([native, downloads, transferBusy], () => {
    for (const [id, job] of jobs) {
      if (job.phase !== 'syncing') continue
      const row = native().find(row => sameTrack(job, row) && row.source_key === job.source)
      if (ready(job) || (!row && job.observed)) {
        jobs.delete(id)
      } else if (row && isPendingDownload(row)) {
        job.observed = true
      } else if (row?.error && sourceErrors.has(row.error) && job.tried.length === 1) {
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
    source_key: job.source,
  })))

  function pending(entry: Track) {
    const job = jobs.get(jobId(entry))
    return Boolean(job && job.phase !== 'retry')
  }

  function retry(id: string) {
    const job = jobs.get(id)
    if (job) enqueue([job])
  }

  async function discard(id: string) {
    const job = jobs.get(id)
    if (!job || job.phase === 'resolving') return false
    const attempt = generation
    if (job.phase === 'syncing') {
      const queued = await readDownloadQueue()
      if (attempt !== generation || jobs.get(id) !== job) return false
      const row = queued.find(row => sameTrack(job, row) && row.source_key === job.source)
      if (!row || !await discardDownload(row.operation_id)) return false
    }
    if (attempt !== generation || jobs.get(id) !== job) return false
    jobs.delete(id)
    return true
  }

  const queue = { enqueuePages, pending, retry, discard, rows }
  provide(albumQueueKey, queue)
  return queue
}

export function useAlbumDownloadQueue() {
  return inject(albumQueueKey)
}
