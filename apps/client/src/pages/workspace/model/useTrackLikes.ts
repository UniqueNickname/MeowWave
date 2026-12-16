import type { CatalogTrack } from '../../../shared/platform'
import { onScopeDispose, ref, watch } from 'vue'
import { readCatalogMetadata } from '../../../shared/platform/catalog'

type LikeState = NonNullable<CatalogTrack['like']>

// Personal state is not part of an immutable recommendation or playback snapshot.
export function useTrackLikes(revision: () => number, profile: () => string = () => '') {
  const states = ref<Record<string, LikeState>>({})
  const checked = new Map<string, { revision: number }>()
  const pending = new Map<string, { revision: number }>()
  const localWrites = new Map<string, number>()
  let scheduled = false
  let disposed = false

  onScopeDispose(() => { disposed = true; pending.clear() })
  watch(profile, () => {
    states.value = {}
    checked.clear()
    pending.clear()
    localWrites.clear()
  }, { flush: 'sync' })

  async function flush() {
    try {
      while (pending.size) {
        if (disposed) return
        const batch = [...pending.entries()].slice(0, 100)
        for (const [id] of batch) pending.delete(id)
        const records = await readCatalogMetadata(batch.map(([id]) => id)).catch(() => undefined)
        if (disposed || !records) continue
        for (const [id, version] of batch) {
          if (revision() !== version.revision || checked.get(id) !== version) continue
          const state = records[id]?.like
          if (state) states.value[id] = state
        }
      }
    } finally {
      scheduled = false
    }
  }

  function read(track: CatalogTrack) {
    const version = revision()
    if (checked.get(track.id)?.revision !== version) {
      const token = { revision: version }
      checked.set(track.id, token)
      pending.set(track.id, token)
      if (!scheduled) {
        scheduled = true
        void Promise.resolve().then(flush)
      }
    }
    return states.value[track.id] ?? track.like
  }

  function remember(track: CatalogTrack, state: LikeState) {
    if (localWrites.get(track.id) !== revision()) states.value[track.id] = state
  }

  function changed(track: CatalogTrack, state: LikeState) {
    states.value[track.id] = state
    localWrites.set(track.id, revision())
    // In-flight reads must not replace a just-written local operation.
    checked.set(track.id, { revision: revision() })
    pending.delete(track.id)
  }

  return { read, remember, changed }
}
