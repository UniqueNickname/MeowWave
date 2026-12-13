import type { components } from '@meowwave/api-client'
import type { RecommendationPage } from './recommendations'
import { invoke } from '@tauri-apps/api/core'

export type ListeningCollection = components['schemas']['RecentItem']
export type ListeningCollectionView = 'collections' | 'frequent'

export function readListeningCollections(view: ListeningCollectionView, cursor?: string): Promise<RecommendationPage<ListeningCollection>> {
  return invoke('recommendations', { action: { operation: 'listening_collections', view, cursor } })
}
