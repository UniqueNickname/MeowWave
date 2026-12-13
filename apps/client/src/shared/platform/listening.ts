import type { components } from '@meowwave/api-client'
import type { RecommendationPage } from './recommendations'
import { invoke } from '@tauri-apps/api/core'

export type ListeningCollection = components['schemas']['RecentItem']
export type ListeningCollectionView = 'collections' | 'frequent'

export function readListeningCollections(view: ListeningCollectionView, cursor?: string, cacheOnly = false): Promise<RecommendationPage<ListeningCollection>> {
  return invoke(cacheOnly ? 'recommendation_cached' : 'recommendations', { action: { operation: 'listening_collections', view, cursor } })
}
