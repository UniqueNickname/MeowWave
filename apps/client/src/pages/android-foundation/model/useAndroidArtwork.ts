import type { ComputedRef, InjectionKey } from 'vue'
import type { AndroidDownloadRow } from '../../../shared/platform'
import { computed, inject, onUnmounted, provide, shallowReactive } from 'vue'
import { androidBrowse } from '../../../shared/platform'

type Kind = 'artist' | 'release' | 'recording' | 'album'
interface Job { key: string, kind: Kind, id: string, artistId?: string }
interface Artwork {
  downloaded: ComputedRef<ReadonlyMap<string, string>>
  cache: Map<string, string | null>
  request: (kind: Kind, id: string, artistId?: string) => () => void
}
const key: InjectionKey<Artwork> = Symbol('android-artwork')
const MAX_CACHE = 72
const jpegData = /^data:image\/jpeg;base64,[A-Za-z0-9+/=]+$/

/** One bounded, profile-scoped original image cache; no user credentials or
 * raw network URLs enter the WebView, and off-screen rows don't start reads. */
export function provideAndroidArtwork(rows: () => readonly AndroidDownloadRow[] | undefined) {
  // Native thumbnails can arrive after an online miss. Keep them reactive and
  // separate from the network LRU so an offline release never keeps a stale miss.
  const downloaded = computed(() => {
    const images = new Map<string, string>()
    for (const row of rows() ?? []) {
      if (!row.cover || row.cover.length >= 360_000 || !jpegData.test(row.cover)) continue
      images.set(`recording:${row.recording_id}`, row.cover)
      if (row.release_id) images.set(`release:${row.release_id}`, row.cover)
    }
    return images
  })
  const cache = shallowReactive(new Map<string, string | null>())
  const jobs = new Map<string, Job>()
  const viewers = new Map<string, number>()
  let active = false
  let timer: ReturnType<typeof setTimeout> | undefined
  let alive = true
  function remember(name: string, value: string | null) {
    cache.set(name, value)
    while (cache.size > MAX_CACHE) {
      const oldest = cache.keys().next().value
      if (oldest) cache.delete(oldest)
      else break
    }
  }
  // The account bridge serializes reads. Keep only visible work waiting behind it.
  async function drain() {
    if (!alive || active || timer || document.hidden) return
    const job = jobs.values().next().value
    if (!job) return
    active = true
    try {
      const result = await (job.kind === 'album' ? androidBrowse.albumArtwork(job.artistId!, job.id) : androidBrowse.artwork(job.kind, job.id))
      if (!alive) return
      if (result.retry_after) {
        timer = setTimeout(() => { timer = undefined; void drain() }, result.retry_after * 1000)
        return
      }
      const url = result.artwork
      remember(job.key, typeof url === 'string' && jpegData.test(url) && url.length < 360_000 ? url : null)
    } catch {
      if (alive) remember(job.key, null)
    } finally {
      if (cache.has(job.key)) jobs.delete(job.key)
      active = false
      void drain()
    }
  }
  function request(kind: Kind, id: string, artistId?: string) {
    const name = `${kind}:${id}`
    viewers.set(name, (viewers.get(name) ?? 0) + 1)
    if (!cache.has(name)) {
      jobs.set(name, { key: name, kind, id, artistId })
      void drain()
    }
    return () => {
      const count = (viewers.get(name) ?? 1) - 1
      if (count) viewers.set(name, count)
      else {
        viewers.delete(name)
        jobs.delete(name)
      }
    }
  }
  document.addEventListener('visibilitychange', drain)
  onUnmounted(() => {
    alive = false
    clearTimeout(timer)
    document.removeEventListener('visibilitychange', drain)
    jobs.clear()
    cache.clear()
  })
  const value = { cache, downloaded, request }
  provide(key, value)
  return value
}
export function useAndroidArtwork() { return inject(key) }
