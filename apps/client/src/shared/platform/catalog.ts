import type { components } from '@meowwave/api-client'
import { invoke } from '@tauri-apps/api/core'

type Artist = Pick<components['schemas']['Artist'], 'id' | 'name'>
export type CatalogTrack = Pick<components['schemas']['Track'], 'id' | 'title' | 'duration_ms' | 'version_kind'> & {
  artists: Artist[]
  like?: { active: boolean; pending: boolean; conflict: boolean }
}

export type CatalogFilter = 'recording' | 'artist' | 'release'
export type CatalogView = { kind: 'recent' | 'liked' } | { kind: 'search'; query: string; filter?: CatalogFilter }
type DeviceReport = Omit<components['schemas']['Availability'], 'recording_id'>
export type CatalogEntry =
  | { kind: 'recording'; recording: CatalogTrack; device_reports?: DeviceReport[] }
  | { kind: 'artist'; artist: Artist }
  | { kind: 'release'; release: Pick<components['schemas']['Release'], 'id' | 'title'> & { artists: Artist[] } }

interface CatalogPage {
  items: CatalogEntry[]
  next_cursor: string | null
  cached: boolean
  likes_pending?: boolean
}

export function readCatalogPage(view: CatalogView, cursor: string | null): Promise<CatalogPage> {
  return invoke('catalog_page', { view, cursor })
}
