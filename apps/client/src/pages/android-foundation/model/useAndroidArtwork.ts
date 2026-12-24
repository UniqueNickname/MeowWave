import type { InjectionKey } from 'vue'
import { inject, onUnmounted, provide, shallowReactive } from 'vue'
import { androidBrowse } from '../../../shared/platform'

type Kind = 'artist' | 'release' | 'recording'
interface Job { key: string, kind: Kind, id: string }
interface Artwork { cache: Map<string, string | null>, request: (kind: Kind, id: string) => void }
const key: InjectionKey<Artwork> = Symbol('android-artwork')
const MAX_CACHE = 72
const jpegData = /^data:image\/jpeg;base64,[A-Za-z0-9+/=]+$/

/** One bounded, profile-scoped original image cache; no user credentials or
 * raw network URLs enter the WebView, and off-screen rows don't start reads. */
export function provideAndroidArtwork() {
  const cache = shallowReactive(new Map<string, string | null>())
  const pending = new Set<string>()
  const jobs: Job[] = []
  let active = 0
  let alive = true
  function remember(name: string, value: string | null) {
    cache.set(name, value)
    while (cache.size > MAX_CACHE) {
      const oldest = cache.keys().next().value
      if (oldest) cache.delete(oldest)
      else break
    }
  }
  function drain() {
    if (!alive) return
    while (active < 2 && jobs.length) {
      const job = jobs.shift()!
      active++
      void androidBrowse.artwork(job.kind, job.id).then(result => {
        if (!alive) return
        const url = result.artwork
        remember(job.key, typeof url === 'string' && jpegData.test(url) && url.length < 360_000 ? url : null)
      }).catch(() => { if (alive) remember(job.key, null) }).finally(() => {
        active--
        pending.delete(job.key)
        drain()
      })
    }
  }
  function request(kind: Kind, id: string) {
    const name = `${kind}:${id}`
    if (!id || !alive || cache.has(name) || pending.has(name)) return
    pending.add(name)
    jobs.unshift({ key: name, kind, id })
    if (jobs.length > 24) {
      const dropped = jobs.pop()
      if (dropped) pending.delete(dropped.key)
    }
    drain()
  }
  onUnmounted(() => { alive = false; jobs.length = 0; cache.clear(); pending.clear() })
  const value = { cache, request }
  provide(key, value)
  return value
}
export function useAndroidArtwork() { return inject(key) }
