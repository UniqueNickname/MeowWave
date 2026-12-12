import type { InjectionKey } from 'vue'
import type { CatalogTrack } from '../../../shared/platform/catalog'
import { computed, inject, onScopeDispose, provide, shallowReactive, watch } from 'vue'
import { readPlayerRecording } from '../../../shared/platform/catalog'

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
  const pending = new Map<string, Promise<void>>()
  let generation = 0
  let chain = Promise.resolve()
  watch(scope, () => {
    generation++
    records.clear()
    pending.clear()
    chain = Promise.resolve()
  }, { flush: 'sync' })
  onScopeDispose(() => { generation++; records.clear(); pending.clear() })

  function remember(track: CatalogTrack) {
    records.set(track.id, mergeTrackMetadata(records.get(track.id), track))
  }

  function refresh(id: string) {
    if (pending.has(id)) return
    const token = generation
    const task = chain.then(async () => {
      if (token !== generation) return
      const track = await readPlayerRecording(id).catch(() => null)
      if (token !== generation || !track) return
      remember(track)
      if (id !== track.id) records.set(id, track)
    }).finally(() => {
      if (pending.get(id) === task) pending.delete(id)
    })
    pending.set(id, task)
    chain = task
  }

  function resolve(track: CatalogTrack) {
    const current = records.get(track.id)
    if (!current) return track
    return {
      ...mergeTrackMetadata(track, current),
      disc: track.disc, position: track.position, track_number: track.track_number,
      like: track.like ?? current.like,
    }
  }
  return { remember, refresh, resolve, revision, scope }
}

const key: InjectionKey<ReturnType<typeof createStore>> = Symbol('track-metadata')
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
