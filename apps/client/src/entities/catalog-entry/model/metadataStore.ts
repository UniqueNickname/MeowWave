import type { InjectionKey } from 'vue'
import type { CatalogTrack } from '../../../shared/platform/catalog'
import { computed, inject, onScopeDispose, provide, shallowReactive, watch } from 'vue'
import { readCatalogMetadata } from '../../../shared/platform/catalog'

// A newer projection replaces the old one; context placement and personal
// like state are not shared metadata. Legacy snapshots are only fallbacks.
export function mergeTrackMetadata(previous: CatalogTrack | undefined, incoming: CatalogTrack): CatalogTrack {
  if (!previous) return incoming
  const before = previous.metadata?.revision ?? -1
  const after = incoming.metadata?.revision ?? -1
  if (after > before) return incoming
  if (after < before) return previous
  return {
    ...previous, ...incoming,
    artists: incoming.artists.length ? incoming.artists : previous.artists,
    duration_ms: incoming.duration_ms ?? previous.duration_ms,
    metadata: incoming.metadata ? {
      ...previous.metadata, ...Object.fromEntries(Object.entries(incoming.metadata).filter(([, value]) => value != null)),
    } as CatalogTrack['metadata'] : previous.metadata,
  }
}

function createStore(scope: () => string, revision: () => number) {
  const records = shallowReactive(new Map<string, CatalogTrack>())
  const requested = new Set<string>()
  const pending = new Set<string>()
  let generation = 0
  let scheduled = false
  let reading = false
  function reset() {
    generation++
    records.clear()
    requested.clear()
    pending.clear()
    scheduled = false
    reading = false
  }
  watch(scope, reset, { flush: 'sync' })
  onScopeDispose(reset)

  function remember(track: CatalogTrack) {
    const current = records.get(track.id)
    const next = mergeTrackMetadata(current, track)
    // Context consumers can derive fresh objects on every render. Avoid a
    // reactive feedback loop when no metadata actually changed.
    if (!current || JSON.stringify(current) !== JSON.stringify(next)) records.set(track.id, next)
  }

  async function flush(token: number) {
    if (token !== generation) return
    scheduled = false
    if (reading || !requested.size) return
    reading = true
    try {
      while (requested.size) {
        if (token !== generation) return
        const ids = [...requested].slice(0, 100)
        ids.forEach(id => { requested.delete(id); pending.add(id) })
        const result = await readCatalogMetadata(ids).catch(() => undefined)
        if (token !== generation) return
        if (result && typeof result === 'object') {
          for (const id of ids) {
            const track = result[id]
            if (!track?.id || !Array.isArray(track.artists)) continue
            remember(track)
            if (id !== track.id) records.set(id, track)
          }
        }
        ids.forEach(id => pending.delete(id))
      }
    } finally {
      if (token === generation) reading = false
    }
  }

  function refresh(id: string) {
    if (pending.has(id) || requested.has(id)) return
    requested.add(id)
    if (reading || scheduled) return
    scheduled = true
    const token = generation
    void Promise.resolve().then(() => flush(token))
  }

  function resolve(track: CatalogTrack) {
    const current = records.get(track.id)
    if (!current) return track
    return {
      ...(track.id === current.id ? mergeTrackMetadata(track, current) : current),
      disc: track.disc, position: track.position, track_number: track.track_number,
      like: track.like ?? current.like,
    }
  }
  return { remember, refresh, resolve, revision, scope }
}

export type TrackMetadataStore = ReturnType<typeof createStore>
const key: InjectionKey<TrackMetadataStore> = Symbol('track-metadata')
export function provideTrackMetadata(scope: () => string, revision: () => number) {
  const store = createStore(scope, revision)
  provide(key, store)
  return store
}
export function useTrackMetadataStore() {
  return inject(key, undefined)
}

export function useTrackMetadata(source: () => CatalogTrack | undefined) {
  const store = useTrackMetadataStore()
  if (store) {
    watch([source, store.scope], ([track]) => {
      if (track) store.remember(track)
    }, { immediate: true })
    watch([() => source()?.id, store.revision, store.scope], ([id]) => {
      if (id) store.refresh(id)
    }, { immediate: true })
  }
  return computed(() => {
    const track = source()
    return track && store ? store.resolve(track) : track
  })
}
