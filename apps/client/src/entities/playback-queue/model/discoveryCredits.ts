import type { InjectionKey } from 'vue'
import type { DiscoveryArtist, DiscoveryTrack } from '../../../shared/platform'
import type { TrackDestination } from './trackMenu'
import { inject, nextTick, onScopeDispose, provide, shallowReactive, watch } from 'vue'
import { discoverCatalog } from '../../../shared/platform'

function destinations(artists: DiscoveryArtist[]): TrackDestination[] {
  return Array.from(new Map(artists.map(artist => [artist.id, artist])).values(), artist => ({
    kind: 'discovery', scope: 'artist', id: artist.id, title: artist.name, artwork: artist.artwork,
  }))
}

function createCredits() {
  const cache = shallowReactive(new Map<string, TrackDestination[]>())
  const pending = new Map<string, Promise<TrackDestination[]>>()

  function known(track: DiscoveryTrack) {
    return cache.get(track.id) ?? (track.contributors ? destinations([track.artist, ...track.contributors]) : undefined)
  }

  function label(track: DiscoveryTrack) {
    return (known(track) ?? destinations([track.artist])).map(artist => artist.title).join(', ')
  }

  async function load(track: DiscoveryTrack): Promise<TrackDestination[]> {
    const existing = known(track)
    if (existing) return existing
    const inFlight = pending.get(track.id)
    if (inFlight) return inFlight
    const primary = destinations([track.artist])
    const request = discoverCatalog({ scope: 'recording', id: track.id, offset: 0 }).then((result) => {
      const exact = result?.tracks?.find(item => item.id === track.id)
      if (!exact || !Array.isArray(result.artists)) return primary
      const artists = destinations([exact.artist, ...(exact.contributors ?? result.artists)])
      if (cache.size >= 500) {
        const oldest = cache.keys().next().value
        if (oldest !== undefined) cache.delete(oldest)
      }
      cache.set(track.id, artists)
      return artists
    }).catch(() => primary).finally(() => { pending.delete(track.id) })
    pending.set(track.id, request)
    return request
  }

  return { known, label, load }
}

const key: InjectionKey<ReturnType<typeof createCredits>> = Symbol('discovery-credits')

export function provideDiscoveryCredits() {
  provide(key, createCredits())
}

export function useDiscoveryCredits() {
  return inject(key, createCredits, true)
}

// Resolve only rows in the viewport, one request at a time. Playback and menus
// share the same in-flight requests and verified metadata.
export function useVisibleDiscoveryCredits(root: () => HTMLElement | undefined, tracks: () => DiscoveryTrack[]) {
  const credits = useDiscoveryCredits()
  let observer: IntersectionObserver | undefined
  let generation = 0

  watch([root, tracks], async () => {
    const request = ++generation
    observer?.disconnect()
    await nextTick()
    const element = root()
    if (!element || request !== generation) return
    const list = tracks()
    const visible = new Set<string>()
    const attempted = new Set<string>()
    let running = false

    async function drain() {
      if (running) return
      running = true
      try {
        while (true) {
          if (request !== generation) break
          const track = list.find(item => visible.has(item.id) && !attempted.has(item.id) && !credits.known(item))
          if (!track) break
          attempted.add(track.id)
          await credits.load(track)
        }
      } finally {
        running = false
      }
    }

    if (typeof IntersectionObserver === 'undefined') {
      for (const track of list.slice(0, 25)) visible.add(track.id)
      void drain()
      return
    }
    observer = new IntersectionObserver((entries) => {
      if (request !== generation) return
      for (const entry of entries) {
        const id = (entry.target as HTMLElement).dataset.discoveryTrack
        if (!id) continue
        if (entry.isIntersecting) visible.add(id)
        else visible.delete(id)
      }
      void drain()
    })
    for (const row of element.querySelectorAll('[data-discovery-track]')) observer.observe(row)
  }, { immediate: true, flush: 'post' })

  onScopeDispose(() => {
    generation++
    observer?.disconnect()
  })
  return credits
}
