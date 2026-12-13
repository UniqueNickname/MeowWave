import type { InjectionKey } from 'vue'
import type { CatalogTrack, DiscoveryTrack, DownloadItem } from '../../../shared/platform'
import { computed, inject, provide, shallowReactive, watch } from 'vue'
import { readPreference, writePreference } from '../../../shared/preferences'

export interface ReleaseCardTarget {
  catalogId?: string
  discoveryId?: string
  title: string
  artists: string[]
}

type ReleaseIdentity = Pick<ReleaseCardTarget, 'catalogId' | 'discoveryId'>
type Membership = string[][]

function releaseKeys(target: ReleaseIdentity) {
  return [
    ...(target.discoveryId ? [`discovery:${target.discoveryId}`] : []),
    ...(target.catalogId ? [`catalog:${target.catalogId}`] : []),
  ]
}

export function catalogReleaseMembers(tracks: readonly CatalogTrack[]): Membership {
  return tracks.map(track => [
    `catalog:${track.id}`,
    ...(track.metadata?.discovery_id ? [`discovery:${track.metadata.discovery_id}`] : []),
  ])
}

export function discoveryReleaseMembers(tracks: readonly DiscoveryTrack[]): Membership {
  return tracks.map(track => [`discovery:${track.id}`])
}

const trackKeyPattern = /^(?:catalog|discovery):.+$/

function decode(raw: string | null): Membership | undefined {
  if (!raw) return undefined
  try {
    const value: unknown = JSON.parse(raw)
    if (Array.isArray(value) && value.length && value.every(row => Array.isArray(row)
      && row.length && row.every(key => typeof key === 'string' && trackKeyPattern.test(key)))) {
      return value as Membership
    }
  } catch {
    // Invalid local presentation cache is not a library or audio error.
  }
}

function createStore(scope: () => string, inventory: () => DownloadItem[]) {
  // One preference per exact release and profile. No remote reads, expiry
  // polling or file scans: refresh membership only from a real album view.
  const memberships = shallowReactive(new Map<string, Membership>())
  const storageKey = (profile: string, key: string) => `meowwave.release-members.v1.${JSON.stringify([profile, key])}`
  const persisted = new Map<string, Membership | undefined>()
  watch(scope, () => {
    memberships.clear()
    persisted.clear()
  }, { flush: 'sync' })

  function remember(target: ReleaseIdentity, tracks: Membership) {
    if (!tracks.length) return
    const payload = JSON.stringify(tracks)
    for (const key of releaseKeys(target)) {
      if (JSON.stringify(memberships.get(key)) === payload) continue
      memberships.set(key, tracks)
      writePreference(storageKey(scope(), key), payload)
    }
  }

  function membership(target: ReleaseIdentity) {
    const profile = scope()
    for (const key of releaseKeys(target)) {
      const current = memberships.get(key)
      if (current) return current
      if (!persisted.has(key)) persisted.set(key, decode(readPreference(storageKey(profile, key))))
      const known = persisted.get(key)
      if (known) return known
    }
  }

  const identities = computed(() => new Set(inventory().flatMap(item => [
    `catalog:${item.recording_id}`,
    ...(item.discovery_track_id ? [`discovery:${item.discovery_track_id}`] : []),
    ...(item.identity_keys ?? []),
  ])))
  const associated = computed(() => {
    const releases = new Map<string, Set<string>>()
    for (const item of inventory()) {
      const keys = [
        ...(item.discovery_album_id ? [`discovery:${item.discovery_album_id}`] : []),
        ...(item.artwork_key && !item.artwork_key.startsWith('https://') ? [`catalog:${item.artwork_key}`] : []),
      ]
      for (const key of keys) {
        const ids = releases.get(key) ?? new Set<string>()
        ids.add(item.recording_id)
        releases.set(key, ids)
      }
    }
    return releases
  })

  function status(target: ReleaseIdentity) {
    const known = membership(target)
    if (known) {
      const count = known.filter(keys => keys.some(key => identities.value.has(key))).length
      return { count, total: known.length }
    }
    // A precise local album ID proves a partial association, not completeness.
    const ids = new Set(releaseKeys(target).flatMap(key => [...(associated.value.get(key) ?? [])]))
    return { count: ids.size, total: undefined }
  }

  return { remember, membership, status }
}

const key: InjectionKey<ReturnType<typeof createStore>> = Symbol('release-download-inventory')
export function provideReleaseDownloadInventory(scope: () => string, inventory: () => DownloadItem[]) {
  const store = createStore(scope, inventory)
  provide(key, store)
  return store
}

export function useReleaseDownloadInventory() {
  return inject(key, undefined)
}

export function useReleaseDownloadStatus(source: () => ReleaseCardTarget) {
  const store = useReleaseDownloadInventory()
  return computed(() => store?.status(source()))
}
