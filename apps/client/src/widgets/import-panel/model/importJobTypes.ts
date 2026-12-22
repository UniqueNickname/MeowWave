import type { ImportConfirmResult, ImportItemInput, ImportPreviewResult, ImportSource, MusicSearchProvider } from '../../../shared/platform'
import type { ImportConfirmation } from '../../../shared/platform/imports'
import type { MissingChoice } from './missingLookup'

export interface ImportJobInput {
  source: ImportSource
  items: ImportItemInput[]
  initialTitle: string
  sourceAlbums?: Record<string, string>
}

export interface ImportLookupRow {
  choices: MissingChoice[]
  partial: boolean
  disabled?: boolean
  // Legacy checkpoints only; these values are never read or written by lookup.
  searchedAudioProviders?: MusicSearchProvider[]
  rejectedAudioIds?: string[]
  failed?: boolean
  pending?: { choice: MissingChoice; operationId: string }
  recordingId?: string
  automatic?: boolean
}

export type ImportJobPhase = 'queued' | 'running' | 'paused' | 'review' | 'confirming' | 'completed' | 'error'

export interface ImportJob extends ImportJobInput {
  id: string
  title: string
  alsoLike: boolean
  phase: ImportJobPhase
  report: ImportPreviewResult | null
  result: ImportConfirmResult | null
  rows: Record<string, ImportLookupRow>
  selected: Record<string, string>
  autoSelected?: Record<string, string>
  playlistId: string
  confirmation?: ImportConfirmation
  // Historical checkpoint name: also used for automatic CSV collections.
  autoYandex?: boolean
  yandexAnalyzed?: Record<string, boolean>
  yandexDone?: Record<string, 'imported' | 'missing' | 'unavailable'>
  yandexElapsedMs?: number // Legacy checkpoint; combined time cannot estimate distinct work.
  yandexTiming?: { artistMs: number; artists: number; trackMs: number; tracks: number }
  yandexRetry?: boolean
  yandexCreateRequest?: ImportConfirmation
  yandexRetryRequest?: ImportConfirmation
  syncFailed?: boolean
  error?: boolean
}

export function automaticCollectionSource(source: ImportSource) {
  return source === 'yandex' || source === 'csv'
}

export function missingRows(job: ImportJob) {
  return job.report?.preview.items.filter(item => item.state === 'unmatched' || item.state === 'unavailable') ?? []
}

export function readyCount(job: ImportJob) {
  if (job.autoYandex) return job.result?.imported.length ?? Object.values(job.yandexDone ?? {}).filter(state => state === 'imported').length
  return job.report?.preview.items.filter(item => item.state !== 'duplicate'
    && job.selected[item.line_id] !== ''
    && (item.state === 'exact' || job.selected[item.line_id] || job.rows[item.line_id]?.recordingId)).length ?? 0
}

export function checkedCount(job: ImportJob) {
  if (job.autoYandex) return Math.min(job.items.length,
    Object.keys(job.yandexDone ?? {}).length + (job.report?.preview.items.filter(item => item.state === 'duplicate').length ?? 0))
  return (job.report?.preview.items ?? []).filter(item =>
    !['unmatched', 'unavailable'].includes(item.state) || Boolean(job.rows[item.line_id]),
  ).length
}

export function preparingCount(job: ImportJob) {
  return Object.values(job.rows).filter(row => !!row.pending).length
}

export function canEditMatches(job: ImportJob) {
  return !job.autoYandex && !job.confirmation && ['queued', 'running', 'paused', 'review'].includes(job.phase)
}
