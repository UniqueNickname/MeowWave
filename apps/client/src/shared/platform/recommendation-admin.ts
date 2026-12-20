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

export type RecommendationJob = components['schemas']['RecommendationJob']
export type RecommendationJobInput = components['schemas']['RecommendationJobInput']
type JobList = components['schemas']['RecommendationJobList']

export function readRecommendationJobs(): Promise<JobList> {
  return invoke('recommendation_admin_jobs', { action: { operation: 'list' } })
}

export function enqueueRecommendationJobs(change: RecommendationJobInput, requestId: string): Promise<JobList> {
  return invoke('recommendation_admin_jobs', { action: { operation: 'enqueue', change, request_id: requestId } })
}

export function changeRecommendationJob(operation: 'cancel' | 'retry', jobId: string, requestId: string): Promise<unknown> {
  return invoke('recommendation_admin_jobs', { action: { operation, job_id: jobId, request_id: requestId } })
}

export type RecommendationDiagnosticsHistory = components['schemas']['RecommendationDiagnosticsHistory']
export type RecommendationTuning = components['schemas']['RecommendationTuning']
type TuningOverview = components['schemas']['RecommendationTuningOverview']
export type RecommendationTuningChange = components['schemas']['RecommendationTuningChange']

export function readRecommendationHistory(cursor?: string): Promise<RecommendationDiagnosticsHistory> {
  return invoke('recommendation_admin_jobs', { action: { operation: 'history', cursor } })
}

export function readRecommendationTuning(): Promise<TuningOverview> {
  return invoke('recommendation_admin_jobs', { action: { operation: 'tuning', preview: false } })
}

export function previewRecommendationTuning(change: RecommendationTuningChange): Promise<TuningOverview> {
  return invoke('recommendation_admin_jobs', { action: { operation: 'tuning', preview: true, change } })
}

export function saveRecommendationTuning(change: RecommendationTuningChange, requestId: string): Promise<{ version: number }> {
  return invoke('recommendation_admin_jobs', { action: { operation: 'tuning', preview: false, change, request_id: requestId } })
}
