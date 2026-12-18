import type { components } from '@meowwave/api-client'
import { invoke } from './invoke'

export type RecommendationSettings = components['schemas']['RecommendationSettings']
export type RecommendationSettingsChange = components['schemas']['RecommendationSettingsChange']
export type RecommendationRule = components['schemas']['RecommendationRule']
export type RecommendationGenerationPolicy = components['schemas']['RecommendationGenerationPolicy']

export function readRecommendationSettings(): Promise<RecommendationSettings> {
  return invoke('recommendation_admin_read')
}

export function saveRecommendationSettings(change: RecommendationSettingsChange, requestId: string): Promise<{ version: number }> {
  return invoke('recommendation_admin_save', { change, requestId })
}
