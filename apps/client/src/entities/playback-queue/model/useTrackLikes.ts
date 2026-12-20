import type { CatalogTrack } from '../../../shared/platform'
import type { DiscoveryTrackState } from '../../../shared/platform/catalog'
import { onScopeDispose, ref, shallowReactive, shallowRef, triggerRef, watch } from 'vue'
import { CollectionCache, collectionWeight } from '../../../shared/collections'
import { readCatalogMetadata, readDiscoveryTrackStates } from '../../../shared/platform/catalog'

type LikeState = NonNullable<CatalogTrack['like']>
interface Token { revision: number; profile: string }
interface Alias { revision: number; state: DiscoveryTrackState }
const budget = 20000
const batchSize = 100
const discoveryId = /^(?:(?:(?:bc|ne|mc)-t-)?[1-9]\d{0,19}|kh-t-[\w/%.,!~+()-]{6,213})$/

function boundedSet<K, V>(map: Map<K, V>, key: K, value: V, limit = budget) {
  map.delete(key)
  map.set(key, value)
  if (map.size > limit) map.delete(map.keys().next().value!)
}

// Personal state belongs to the active workspace/profile, not immutable snapshots.
export function useTrackLikes(revision: () => number, profile: () => string = () => '') {
  const states = shallowReactive(new Map<string, LikeState>())
  const checked = new Map<string, Token>()
  const pending = new Map<string, Token>()
  const localWrites = new Map<string, number>()
  const aliases = shallowRef(new CollectionCache<string, Alias>(
    state => collectionWeight(state, 1), { entries: 6000, items: 6000, bytes: 12 * 1024 * 1024 },
  ))
  const externalPending = shallowReactive(new Map<string, Token>())
  const published = shallowReactive(new Set<string>())
  const profileChanged = ref(false)
  let scheduled = false
  let externalScheduled = false
  let disposed = false

  function clearAliases() {
    aliases.value.clear()
    triggerRef(aliases)
    externalPending.clear()
  }
  onScopeDispose(() => {
    disposed = true
    pending.clear()
    clearAliases()
  })
  watch(profile, () => {
    profileChanged.value = true
    states.clear()
    checked.clear()
    pending.clear()
    localWrites.clear()
    published.clear()
    clearAliases()
  }, { flush: 'sync' })
  watch(revision, () => externalPending.clear(), { flush: 'sync' })

  function current(token: Token) {
    return !disposed && revision() === token.revision && profile() === token.profile
  }

  async function flush() {
    try {
      while (pending.size) {
        if (disposed) return
        const batch = [...pending.entries()].slice(0, batchSize)
        for (const [id] of batch) pending.delete(id)
        const records = await readCatalogMetadata(batch.map(([id]) => id)).catch(() => undefined)
        for (const [id, token] of batch) {
          if (!current(token) || checked.get(id) !== token) continue
          if (!records) {
            checked.delete(id)
            continue
          }
          const state = records[id]?.like
          if (state) boundedSet(states, id, state)
        }
      }
    } finally {
      scheduled = false
    }
  }

  function remember(track: CatalogTrack, state: LikeState, token: Token = { revision: revision(), profile: profile() }) {
    if (!current(token) || localWrites.get(track.id) === token.revision) return
    boundedSet(states, track.id, state)
    boundedSet(checked, track.id, token)
    pending.delete(track.id)
  }

  function read(track: CatalogTrack) {
    const version = revision()
    const owner = profile()
    if (checked.get(track.id)?.revision !== version) {
      const token = { revision: version, profile: owner }
      // Pages feed verified projections through remember(). Snapshots lacking a
      // current projection hydrate together once for the active revision.
      boundedSet(checked, track.id, token)
      boundedSet(pending, track.id, token)
      if (!scheduled) {
        scheduled = true
        void Promise.resolve().then(flush)
      }
    }
    return states.get(track.id) ?? (profileChanged.value ? undefined : track.like)
  }

  function changed(track: Pick<CatalogTrack, 'id'>, state: LikeState) {
    boundedSet(states, track.id, state)
    boundedSet(localWrites, track.id, revision())
    // In-flight reads must not replace a just-written local operation.
    boundedSet(checked, track.id, { revision: revision(), profile: profile() })
    pending.delete(track.id)
  }

  async function flushAliases() {
    try {
      while (externalPending.size) {
        if (disposed) return
        const batch = [...externalPending.entries()].slice(0, batchSize)
        const records = await readDiscoveryTrackStates(batch.map(([id]) => id)).catch(() => undefined)
        for (const [id, token] of batch) {
          if (!current(token) || externalPending.get(id) !== token) continue
          externalPending.delete(id)
          const value = records?.[id]
          if (!value) continue
          if (value.kind === 'known' && value.recording.like) {
            remember(value.recording, value.recording.like, token)
            if (value.recording.like.active || value.recording.like.conflict) published.delete(id)
          }
          aliases.value.set(id, { revision: token.revision, state: value })
        }
        triggerRef(aliases)
      }
    } finally {
      externalScheduled = false
    }
  }

  function loadDiscovery(ids: readonly string[]) {
    for (const id of ids) {
      if (!discoveryId.test(id) || discoveryFresh(id) || externalPending.has(id)) continue
      boundedSet(externalPending, id, { revision: revision(), profile: profile() })
    }
    if (externalPending.size && !externalScheduled) {
      externalScheduled = true
      void Promise.resolve().then(flushAliases)
    }
  }

  function discoveryLookupPending(id: string) {
    return externalPending.has(id)
  }

  function discoveryState(id: string) {
    return aliases.value.get(id)?.state
  }

  function discoveryFresh(id: string) {
    return aliases.value.get(id)?.revision === revision()
  }

  function discoveryLike(id: string) {
    const value = discoveryState(id)
    const state = value?.kind === 'known' ? states.get(value.recording.id) : undefined
    if (published.has(id)) return { active: true, pending: true, conflict: false }
    return state
  }

  function discoveryPublicationPending(id: string) {
    return published.has(id)
  }

  function discoveryPublished(id: string) {
    published.add(id)
    if (published.size > budget) published.delete(published.values().next().value!)
    aliases.value.delete(id)
    triggerRef(aliases)
    externalPending.delete(id)
    loadDiscovery([id])
  }

  return { read, remember, changed, discoveryState, discoveryLike, discoveryFresh, discoveryLookupPending, loadDiscovery, discoveryPublicationPending, discoveryPublished, profile }
}

export type TrackLikes = ReturnType<typeof useTrackLikes>
