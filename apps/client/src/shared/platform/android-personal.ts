import type { components } from '@meowwave/api-client'
import type { Playlist } from './playlists'
import { invoke } from './invoke'

export type AndroidRecommendation = components['schemas']['Collection']
export type AndroidRecommendationItem = components['schemas']['CollectionItem']
export type AndroidStation = components['schemas']['Station']
export type AndroidRadio = components['schemas']['StreamBatch'] & { cached?: boolean }
export type AndroidHistory = components['schemas']['Attempt']
export type AndroidStat = components['schemas']['StatRow']
export type AndroidStatDimension = 'recording' | 'artist' | 'context'
interface Page<T> { items: T[], has_more: boolean, next_cursor?: string, cached?: boolean }
interface Cache { cursor: string | null, cache_only: boolean }
type Request =
  | ({ action: 'collections', kind: AndroidRecommendation['kind'] } & Cache)
  | ({ action: 'items', id: string } & Cache)
  | ({ action: 'stations' | 'history' } & Cache)
  | ({ action: 'stats', dimension: AndroidStatDimension, days: 7 | 30 | 90 | null } & Cache)
  | { action: 'radio', seed_kind: AndroidStation['seed_kind'], seed_id: string, operation_id: string, cache_only: boolean }
  | { action: 'save_collection', id: string, title: string, operation_id: string }
  | { action: 'save_radio', id: string, revision: number, title: string, operation_id: string }
function personal<T>(request: Request): Promise<T> { return invoke<T>('android_personal', { request }) }
export const androidPersonal = {
  collections: (kind: AndroidRecommendation['kind'], cursor: string | null = null, cacheOnly = false) => personal<Page<AndroidRecommendation>>({ action: 'collections', kind, cursor, cache_only: cacheOnly }),
  items: (id: string, cursor: string | null = null, cacheOnly = false) => personal<Page<AndroidRecommendationItem> & { collection?: AndroidRecommendation }>({ action: 'items', id, cursor, cache_only: cacheOnly }),
  stations: (cursor: string | null = null, cacheOnly = false) => personal<Page<AndroidStation>>({ action: 'stations', cursor, cache_only: cacheOnly }),
  radio: (seedKind: AndroidStation['seed_kind'], seedId: string, operationId: string, cacheOnly = false) => personal<AndroidRadio>({ action: 'radio', seed_kind: seedKind, seed_id: seedId, operation_id: operationId, cache_only: cacheOnly }),
  history: (cursor: string | null = null, cacheOnly = false) => personal<Page<AndroidHistory>>({ action: 'history', cursor, cache_only: cacheOnly }),
  stats: (dimension: AndroidStatDimension, days: 7 | 30 | 90 | null, cursor: string | null = null, cacheOnly = false) => personal<Page<AndroidStat>>({ action: 'stats', dimension, days, cursor, cache_only: cacheOnly }),
  saveCollection: (id: string, title: string, operationId: string) => personal<Playlist>({ action: 'save_collection', id, title, operation_id: operationId }),
  saveRadio: (id: string, revision: number, title: string, operationId: string) => personal<Playlist>({ action: 'save_radio', id, revision, title, operation_id: operationId }),
}
