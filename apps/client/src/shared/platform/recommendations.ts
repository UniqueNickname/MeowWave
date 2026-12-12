import type { components } from '@meowwave/api-client'
import { invoke } from '@tauri-apps/api/core'

export type RecommendationCollection = components['schemas']['Collection']
export type RecommendationItem = components['schemas']['CollectionItem']
export type RecommendationStation = components['schemas']['Station']
export type RecommendationStream = components['schemas']['StreamBatch']
export type RecommendationSeed = RecommendationStation['seed_kind']

export interface RecommendationPage<Item> {
  items: Item[]
  has_more: boolean
  next_cursor?: string
  cached?: boolean
}

export function readRecommendationCollections(kind: 'daily_mix' | 'weekly_releases'): Promise<RecommendationPage<RecommendationCollection>> {
  return invoke('recommendations', { action: { operation: 'collections', kind } })
}

export function readRecommendationItems(collectionId: string, home = false, cursor?: string): Promise<RecommendationPage<RecommendationItem>> {
  return invoke('recommendations', { action: { operation: 'items', collection_id: collectionId, home, cursor } })
}

export function readRecommendationStations(cursor?: string): Promise<RecommendationPage<RecommendationStation>> {
  return invoke('recommendations', { action: { operation: 'radios', cursor } })
}

export function startRecommendationRadio(seedKind: RecommendationSeed, seedId: string, operationId: string): Promise<RecommendationStream> {
  return invoke('recommendations', {
    action: { operation: 'start', seed_kind: seedKind, seed_id: seedId, operation_id: operationId },
  })
}

export function nextRecommendationRadio(streamId: string, revision: number, operationId: string): Promise<RecommendationStream> {
  return invoke('recommendations', {
    action: { operation: 'next', stream_id: streamId, revision, operation_id: operationId },
  })
}

export async function setLessLikeThis(recordingId: string, active = true): Promise<void> {
  await invoke('recommendations', { action: { operation: 'feedback', recording_id: recordingId, active } })
}
