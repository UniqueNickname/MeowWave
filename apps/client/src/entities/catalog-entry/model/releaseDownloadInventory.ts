import type { InjectionKey } from 'vue'
import type { DownloadItem } from '../../../shared/platform'
import { computed, inject, onScopeDispose, provide, shallowReactive, watch } from 'vue'
import { discoverCatalog, readCatalogPage } from '../../../shared/platform'

export interface ReleaseCardTarget {
  catalogId?: string
  discoveryId?: string
  title: string
  artists: string[]
}

interface Membership {
  tracks: string[][]
  complete: boolean
  checkedAt: number
}

const normalize = (value: string) => value.trim().normalize('NFKC').toLowerCase()
const releaseKey = (target: ReleaseCardTarget) => target.discoveryId ? `discovery:${target.discoveryId}` : `catalog:${target.catalogId}`

function associated(item: DownloadItem, target: ReleaseCardTarget) {
  return Boolean((target.discoveryId && item.discovery_album_id === target.discoveryId)
    || (target.catalogId && item.artwork_key === target.catalogId))
}

// Do not enumerate an artist's entire discography just to paint badges.
// A title hint can schedule verification, but only exact IDs count files.
function mayContain(item: DownloadItem, target: ReleaseCardTarget) {
  if (associated(item, target)) return true
  if (target.discoveryId && item.discovery_album_id) return false
  return Boolean(item.album && normalize(item.album) === normalize(target.title)
    && (!item.artist || !target.artists.length
      || target.artists.some(artist => item.artist?.split(', ').some(name => normalize(name) === normalize(artist)))))
}

async function readMembership(target: ReleaseCardTarget, current: () => boolean): Promise<Membership> {
  const tracks: string[][] = []
  let complete = true
  try {
    if (target.discoveryId) {
      let offset: number | null = 0
      const seen = new Set<number>()
      while (offset !== null) {
        if (!current()) throw new Error('Release no longer visible')
        if (seen.has(offset)) throw new Error('Repeated release offset')
        seen.add(offset)
        const page = await discoverCatalog({ scope: 'release', id: target.discoveryId, offset })
        tracks.push(...page.tracks.map(track => [`discovery:${track.id}`]))
        if (page.partial) complete = false
        offset = page.next_offset
      }
    } else if (target.catalogId) {
      let cursor: string | null = null
      const seen = new Set<string>()
      do {
        if (!current()) throw new Error('Release no longer visible')
        const page = await readCatalogPage({ kind: 'release', id: target.catalogId, title: target.title }, cursor)
        for (const entry of page.items) {
          if (entry.kind !== 'recording') continue
          const track = entry.recording
          tracks.push([`catalog:${track.id}`, ...(track.metadata?.discovery_id ? [`discovery:${track.metadata.discovery_id}`] : [])])
        }
        cursor = page.next_cursor
        if (cursor && seen.has(cursor)) throw new Error('Repeated release cursor')
        if (cursor) seen.add(cursor)
      } while (cursor)
    }
  } catch {
    complete = false
  }
  return { tracks, complete: complete && tracks.length > 0, checkedAt: Date.now() }
}

function createStore(scope: () => string, inventory: () => DownloadItem[]) {
  const memberships = shallowReactive(new Map<string, Membership>())
  const pending = new Set<string>()
  const subscribers = new Map<string, number>()
  let queue: { key: string; target: ReleaseCardTarget; generation: number }[] = []
  let active = 0
  let generation = 0
  let disposed = false
  let cooldownUntil = 0

  function reset() {
    generation++
    memberships.clear()
    pending.clear()
    queue = []
    cooldownUntil = 0
  }
  watch(scope, reset, { flush: 'sync' })
  onScopeDispose(() => { disposed = true; reset() })

  function drain() {
    if (disposed) return
    if (Date.now() < cooldownUntil) {
      for (const job of queue) pending.delete(job.key)
      queue = []
      return
    }
    while (active < 1 && queue.length) {
      const job = queue.shift()!
      if (!subscribers.has(job.key)) {
        pending.delete(job.key)
        continue
      }
      const current = () => job.generation === generation && subscribers.has(job.key)
      active++
      void readMembership(job.target, current).then((membership) => {
        if (current()) {
          memberships.set(job.key, membership)
          if (!membership.complete) cooldownUntil = Date.now() + 30_000
        }
      }).finally(() => {
        active--
        if (job.generation === generation) pending.delete(job.key)
        drain()
      })
    }
  }

  function subscribe(key: string) {
    subscribers.set(key, (subscribers.get(key) ?? 0) + 1)
    return () => {
      const remaining = (subscribers.get(key) ?? 1) - 1
      if (remaining > 0) {
        subscribers.set(key, remaining)
        return
      }
      subscribers.delete(key)
      if (queue.some(job => job.key === key)) {
        queue = queue.filter(job => job.key !== key)
        pending.delete(key)
      }
    }
  }

  function ensure(target: ReleaseCardTarget) {
    const key = releaseKey(target)
    const previous = memberships.get(key)
    if (Date.now() < cooldownUntil || pending.has(key) || (previous && Date.now() - previous.checkedAt < (previous.complete ? 300_000 : 30_000))) return
    pending.add(key)
    queue = [...queue, { key, target, generation }]
    drain()
  }

  const identities = computed(() => new Set(inventory().flatMap(item => [
    `catalog:${item.recording_id}`,
    ...(item.discovery_track_id ? [`discovery:${item.discovery_track_id}`] : []),
    ...(item.identity_keys ?? []),
  ])))
  const inventorySignature = computed(() => JSON.stringify(inventory().map(item => [item.recording_id, item.discovery_track_id, item.discovery_album_id, item.artwork_key, item.artist, item.album, item.identity_keys])))

  function status(target: ReleaseCardTarget) {
    const membership = memberships.get(releaseKey(target))
    if (!membership) return { count: inventory().filter(item => associated(item, target)).length, total: undefined }
    const count = membership.tracks.filter(keys => keys.some(key => identities.value.has(key))).length
    if (membership.complete) return { count, total: membership.tracks.length }
    // An explicit local release association proves a saved file, but without a
    // complete tracklist it cannot prove that the entire release is downloaded.
    return { count: Math.max(count, inventory().filter(item => associated(item, target)).length), total: undefined }
  }

  return { scope, inventorySignature, subscribe, ensure, status, candidate: (target: ReleaseCardTarget) => inventory().some(item => mayContain(item, target)) }
}

const key: InjectionKey<ReturnType<typeof createStore>> = Symbol('release-download-inventory')
export function provideReleaseDownloadInventory(scope: () => string, inventory: () => DownloadItem[]) {
  provide(key, createStore(scope, inventory))
}

export function useReleaseDownloadStatus(source: () => ReleaseCardTarget) {
  const store = inject(key, undefined)
  if (store) {
    watch(() => releaseKey(source()), (id, _, onCleanup) => {
      onCleanup(store.subscribe(id))
    }, { immediate: true, flush: 'sync' })
    watch([() => releaseKey(source()), store.scope, store.inventorySignature], () => {
      const target = source()
      if (store.candidate(target)) store.ensure(target)
    }, { immediate: true })
  }
  return computed(() => store?.status(source()))
}
