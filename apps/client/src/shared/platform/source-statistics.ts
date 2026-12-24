import { invoke } from './invoke'

export type SourceOrigin = 'youtube' | 'soundcloud' | 'hitmos_fm' | 'bandcamp' | 'netease' | 'flacora' | 'monochrome' | 'khinsider' | 'vk_music' | 'manual' | 'import' | 'unknown'
export type StatisticsOperation = 'search' | 'download' | 'check'
export type StatisticsOutcome = 'success' | 'no_match' | 'canceled' | 'disabled' | 'unsupported' | 'timeout'
  | 'rate_limited' | 'mismatch' | 'unavailable' | 'authentication' | 'local_failure'

export interface SourceInventory {
  files: { origin: SourceOrigin; files: number; bytes: number }[]
}

export interface SourceOperationStats {
  attempts: number
  successes: number
  failures: number
  samples: number
  mean_ms: number | null
  last_error: StatisticsOutcome | null
  last_error_at_ms: number | null
  outcomes: Partial<Record<StatisticsOutcome, number>>
}

export interface SourceStatistics extends SourceInventory {
  window_hours: number
  event_limit: number
  operations: Partial<Record<SourceOrigin, Partial<Record<StatisticsOperation, SourceOperationStats>>>>
}

export function readSourceStatistics(scopeToken: string): Promise<SourceStatistics> {
  return invoke('music_source_statistics', { scopeToken })
}

export function readStorageSourceStatistics(): Promise<SourceStatistics | null> {
  return invoke('storage_admin_source_statistics')
}
