import type { DownloadItem } from '../../../shared/platform'
import { computed, onScopeDispose, shallowRef, watch } from 'vue'
import { readPriorityDownloadedTracks } from '../../../shared/platform/downloads'

export const PRIORITY_DOWNLOAD_LIMIT = 64
const CHECK_INTERVAL = 30_000

/** Independent of the full-library scan; never assert presence from the registry alone. */
export function usePriorityDownloadPresence(online: () => boolean, onProof: (rows: DownloadItem[], ids: ReadonlySet<string>) => void) {
  const interests = shallowRef(new Map<symbol, string[]>())
  const checked = shallowRef(new Set<string>())
  const available = shallowRef<DownloadItem[]>([])
  const requested = computed(() => [...new Set([...interests.value.values()].flat())].slice(0, PRIORITY_DOWNLOAD_LIMIT))
  let sequence = 0
  let pending = false
  let busy = false
  let disposed = false
  let lastCheck = 0

  function refresh(force = false) {
    if (disposed || !online() || !requested.value.length) return
    if (force) {
      sequence++
      lastCheck = 0
    }
    if (!force && lastCheck && Date.now() - lastCheck < CHECK_INTERVAL) return
    if (busy) {
      if (force) pending = true
      return
    }
    busy = true
    lastCheck = Date.now()
    const generation = sequence
    const ids = requested.value
    const expected = new Set(ids)
    void readPriorityDownloadedTracks(ids).then((snapshot) => {
      if (disposed || generation !== sequence || !Array.isArray(snapshot.items)) return
      available.value = snapshot.items.filter(item => expected.has(item.recording_id))
      checked.value = expected
      onProof(available.value, expected)
    }).catch(() => {
      if (generation !== sequence || disposed) return
      // Keep the full scan as fallback, but do not publish failed reads as proof.
      available.value = []
      checked.value = new Set()
      lastCheck = Date.now() - CHECK_INTERVAL + 4_000
    }).finally(() => {
      busy = false
      if (!disposed && pending) {
        pending = false
        refresh()
      }
    })
  }

  watch(() => requested.value.join(','), () => {
    const wanted = new Set(requested.value)
    checked.value = new Set([...checked.value].filter(id => wanted.has(id)))
    available.value = available.value.filter(item => wanted.has(item.recording_id))
    sequence++
    lastCheck = 0
    if (requested.value.length) refresh(true)
  }, { flush: 'sync' })

  function register(ids: () => string[]) {
    const key = Symbol('collection download presence')
    watch(() => ids().slice(0, PRIORITY_DOWNLOAD_LIMIT).join(','), (value) => {
      const next = new Map(interests.value)
      if (value) next.set(key, value.split(','))
      else next.delete(key)
      interests.value = next
    }, { immediate: true })
    onScopeDispose(() => {
      const next = new Map(interests.value)
      next.delete(key)
      interests.value = next
    })
  }

  function reconcileRegistry(previous: DownloadItem[], next: DownloadItem[]) {
    const wanted = requested.value
    if (!wanted.length) return
    const prior = new Map(previous.map(item => [item.recording_id, item.asset_id]))
    const current = new Map(next.map(item => [item.recording_id, item.asset_id]))
    const changed = new Set(wanted.filter(id => prior.has(id) !== current.has(id) || prior.get(id) !== current.get(id)))
    if (!changed.size) return
    checked.value = new Set([...checked.value].filter(id => !changed.has(id)))
    available.value = available.value.filter(item => !changed.has(item.recording_id))
    refresh(true)
  }

  function forget(id?: string) {
    sequence++
    lastCheck = 0
    available.value = id ? available.value.filter(item => item.recording_id !== id) : []
    checked.value = new Set(id ? [...checked.value].filter(x => x !== id) : [])
  }

  onScopeDispose(() => {
    disposed = true
    sequence++
  })
  return { register, refresh, forget, reconcileRegistry, checked, available }
}
