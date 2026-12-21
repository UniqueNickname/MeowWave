import type { components } from '@meowwave/api-client'
import type { Playlist } from './playlists'
import { invoke } from './invoke'

export type RecommendationCollection = components['schemas']['Collection']
export type RecommendationItem = components['schemas']['CollectionItem']
export type RecommendationStation = components['schemas']['Station'] & { offline_playable?: boolean }
export type RecommendationStream = components['schemas']['StreamBatch'] & { cached?: boolean }
export type RecommendationSeed = RecommendationStation['seed_kind']
export type RadioLaunchSeed = RecommendationSeed | 'discovery_artist'

export interface RecommendationPage<Item> {
  items: Item[]
  has_more: boolean
  next_cursor?: string
  cached?: boolean
}

export function readRecommendationCollections(kind: RecommendationCollection['kind'], cacheOnly = false): Promise<RecommendationPage<RecommendationCollection>> {
  return invoke(cacheOnly ? 'recommendation_cached' : 'recommendations', { action: { operation: 'collections', kind } })
}

export function readRecommendationItems(collectionId: string, home = false, cursor?: string, cacheOnly = false): Promise<RecommendationPage<RecommendationItem> & { collection?: RecommendationCollection }> {
  return invoke(cacheOnly ? 'recommendation_cached' : 'recommendations', { action: { operation: 'items', collection_id: collectionId, home, cursor } })
}

export function saveRecommendationPlaylist(collectionId: string, title: string, operationId: string): Promise<Playlist> {
  return invoke('recommendations', { action: { operation: 'save_collection', collection_id: collectionId, title, operation_id: operationId } })
}

export function saveRadioPlaylist(stationId: string, revision: number, title: string, operationId: string): Promise<Playlist> {
  return invoke('recommendations', { action: { operation: 'save_radio', station_id: stationId, revision, title, operation_id: operationId } })
}

export function readRecommendationStations(cursor?: string, cacheOnly = false): Promise<RecommendationPage<RecommendationStation>> {
  return invoke(cacheOnly ? 'recommendation_cached' : 'recommendations', { action: { operation: 'radios', cursor } })
}

export async function prepareDiscoveryRadioArtist(providerId: string): Promise<string> {
  const artist = await invoke<components['schemas']['ArtistIdentity']>('recommendations', {
    action: { operation: 'prepare_discovery_artist', provider_id: providerId },
  })
  return artist.id
}

export function startRecommendationRadio(seedKind: RecommendationSeed, seedId: string, operationId: string, refresh?: boolean): Promise<RecommendationStream> {
  return invoke('recommendations', {
    action: { operation: 'start', seed_kind: seedKind, seed_id: seedId, operation_id: operationId, ...(refresh ? { refresh_radio: true } : {}) },
  })
}

export function startRecommendationWave(operationId: string): Promise<RecommendationStream> {
  return invoke('recommendations', { action: { operation: 'start_wave', operation_id: operationId } })
}

export function nextRecommendationRadio(streamId: string, revision: number, operationId: string): Promise<RecommendationStream> {
  return invoke('recommendations', {
    action: { operation: 'next', stream_id: streamId, revision, operation_id: operationId },
  })
}

export async function setLessLikeThis(recordingId: string, active = true): Promise<void> {
  await invoke('recommendations', { action: { operation: 'feedback', recording_id: recordingId, active } })
}

export interface RecordingFeedbackTarget {
  id: string
  discovery: boolean
}

export interface RecordingFeedbackState {
  active: boolean
  recording_id: string | null
}

export function readRecordingFeedback(target: RecordingFeedbackTarget): Promise<RecordingFeedbackState> {
  return invoke('recommendations', { action: { operation: 'recording_feedback', ...target } })
}

export async function setRecordingFeedback(target: RecordingFeedbackTarget, active: boolean): Promise<void> {
  await invoke('recommendations', { action: { operation: 'recording_feedback', ...target, active } })
}

export function readArtistFeedback(artistId: string): Promise<{ active: boolean; cached?: boolean }> {
  return invoke('recommendations', { action: { operation: 'artist_feedback', artist_id: artistId } })
}

export async function setArtistFeedback(artistId: string, discovery: boolean, active: boolean): Promise<void> {
  const id = discovery && active
    ? (await invoke<components['schemas']['ArtistIdentity']>('recommendations', {
        action: { operation: 'import_discovery_artist', provider_id: artistId },
      })).id
    : artistId
  await invoke('recommendations', { action: { operation: 'artist_feedback', artist_id: id, active } })
}
