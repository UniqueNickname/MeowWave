import type { InjectionKey, ShallowRef } from 'vue'
import type { CatalogTrack } from '../../../shared/platform'
import type { RecommendationCollection } from '../../../shared/platform/recommendations'
import { inject, onScopeDispose, provide, shallowReactive, shallowRef, watch } from 'vue'
import { readCatalogArtwork } from '../../../shared/platform/catalog'
import { readDiscoveryArtwork } from '../../../shared/platform/discovery'
import { retryOptionalArtwork } from '../../../shared/platform/optionalArtwork'
import { readRecommendationItems } from '../../../shared/platform/recommendations'
import { readCollectionSnapshot } from './collectionSnapshot'
import { mixArtworkTracks } from './dailyMixSummary'
import { recommendationTracks } from './tracks'

interface Artwork {
  publishedAt: string
  images: ShallowRef<(string | null)[]>
  dispose: () => void
}

export function createDailyMixArtworkStore() {
  const entries = shallowReactive(new Map<string, Artwork>())
  const pending = new Map<string, Promise<void>>()
  let generation = 0

  function clear() {
    generation++
    for (const entry of entries.values()) entry.dispose()
    entries.clear()
    pending.clear()
  }

  function publish(collection: RecommendationCollection, tracks: readonly CatalogTrack[]) {
    if (collection.kind !== 'daily_mix' || !tracks.length) return
    const previous = entries.get(collection.id)
    if (previous && previous.publishedAt >= collection.published_at) return
    previous?.dispose()
    const images = shallowRef<(string | null)[]>([null, null, null, null])
    const stops: (() => void)[] = []
    const entry: Artwork = {
      publishedAt: collection.published_at,
      images,
      dispose: () => stops.forEach(stop => stop()),
    }
    entries.set(collection.id, entry)
    for (const [index, track] of mixArtworkTracks(tracks, collection.id).entries()) {
      stops.push(retryOptionalArtwork(async () => {
        const local = await readCatalogArtwork('recording', track.id).catch(() => null)
        if (entries.get(collection.id) !== entry) return null
        const url = track.metadata?.artwork_url
        return local ?? (url ? await readDiscoveryArtwork(url).catch(() => null) : null)
      }, (image) => {
        if (entries.get(collection.id) !== entry) return
        const next = [...images.value]
        next[index] = image
        images.value = next
      }))
    }
  }

  async function ensure(collection: RecommendationCollection) {
    const ready = () => {
      const entry = entries.get(collection.id)
      return Boolean(entry && entry.publishedAt >= collection.published_at)
    }
    if (collection.kind !== 'daily_mix' || ready()) return
    const key = JSON.stringify([collection.id, collection.published_at])
    const existing = pending.get(key)
    if (existing) return existing
    const token = generation
    const current = () => token === generation && !ready()
    async function read(cacheOnly: boolean) {
      const snapshot = await readCollectionSnapshot(collection.id, current,
        (id, home, cursor) => readRecommendationItems(id, home, cursor, cacheOnly))
      if (!current() || !snapshot?.collection || snapshot.collection.kind !== 'daily_mix') return
      if (snapshot.collection.published_at < collection.published_at) return
      const tracks = recommendationTracks(snapshot.items).flatMap(track => track.kind === 'catalog' ? [track.recording] : [])
      publish(snapshot.collection, tracks)
    }
    const request = (async () => {
      await read(true).catch(() => undefined)
      if (current()) await read(false).catch(() => undefined)
    })()
    pending.set(key, request)
    void request.finally(() => {
      if (pending.get(key) === request) pending.delete(key)
    })
    return request
  }

  function discardImage(id: string, index: number, image: string) {
    const entry = entries.get(id)
    if (!entry || entry.images.value[index] !== image) return
    const next = [...entry.images.value]
    next[index] = null
    entry.images.value = next
  }

  return { entries, publish, ensure, clear, discardImage }
}

const artworkKey: InjectionKey<ReturnType<typeof createDailyMixArtworkStore>> = Symbol('daily-mix-artwork')

export function provideDailyMixArtwork(profile: () => string) {
  const store = createDailyMixArtworkStore()
  watch(profile, store.clear, { flush: 'sync' })
  onScopeDispose(store.clear)
  provide(artworkKey, store)
  return store
}

export function useDailyMixArtwork() {
  const provided = inject(artworkKey, undefined)
  if (provided) return provided
  const store = createDailyMixArtworkStore()
  onScopeDispose(store.clear)
  return store
}
