import { invoke } from './invoke'

interface Fingerprint { bytes: number; sha256: string }
export type ScanIssue = 'missing' | 'unreadable' | 'unsafe_path' | 'too_large' | 'unsupported' | 'invalid_audio' | 'missing_tags' | 'duplicate' | 'changed' | 'invalid_sidecar'
type ScanEnd = 'completed' | 'canceled' | 'limit_reached' | 'unavailable'
export interface ScanRow {
  name: string
  file: Fingerprint | null
  modified_ms: number | null
  tags: {
    title: string | null
    album: string | null
    artists: string[]
    album_artists: string[]
    composers: string[]
    disc: number | null
    track: number | null
    duration_ms: number | null
    mbid: string | null
    isrc: string | null
    cover: Fingerprint | null
  } | null
  sidecars: { format: 'lrc' | 'txt'; fingerprint: Fingerprint }[]
  issues: ScanIssue[]
}
export interface ScanPage { kind: 'page'; items: ScanRow[]; offset: number; total: number; end: ScanEnd | null }
export interface ScanAssetEvidence {
  index: number
  id: string
  title: string
  artists: string[]
  duration: number
  version?: string | null
  album?: string | null
}
export const AUDIO_ORIGIN_MAX = 80
export type AudioOrigin = { kind: 'batch' } | { kind: 'local' } | { kind: 'custom'; value: string }
export type AudioReviewFlag = 'ready' | 'error' | 'duplicate'
export interface AudioReviewChoice { recording_id: string; title: string }
export interface AudioReviewDecision { origin: AudioOrigin; excluded: boolean; choice: AudioReviewChoice | null }
export interface ConfirmedAudioReviewRow { index: number; recording_id: string; declared_origin: string | null }
export interface AudioReviewDraft {
  revision: number
  origin: string | null
  decisions: Record<number, AudioReviewDecision | undefined>
  confirmed: ConfirmedAudioReviewRow[] | null
}
export type AudioReviewEdit =
  | { kind: 'batch_origin'; value: string }
  | { kind: 'row_origin'; index: number; origin: AudioOrigin }
  | { kind: 'choose'; index: number; choice: AudioReviewChoice }
  | { kind: 'exclude'; indices: number[]; excluded: boolean }
  | { kind: 'accept'; choices: { index: number; choice: AudioReviewChoice }[] }
  | { kind: 'confirm' }
  | { kind: 'reopen' }

export type AudioImportAction = 'pause' | 'resume' | 'cancel' | 'retry'
export interface AudioImportJob {
  id: string
  scan_id?: string
  scan_total?: number | null
  revision: number
  offer_to_storage: boolean
  state: 'queued' | 'active' | 'paused' | 'canceled' | 'finished'
  total: number
  total_bytes: number
  imported: number
  imported_bytes: number
  failed: number
  canceled: number
  stage: 'preparing' | 'copying' | 'committing' | null
  last_error: 'file_changed' | 'invalid_audio' | 'catalog_unavailable' | 'storage_unavailable' | null
}

type Request = { operation: 'pick'; selection: 'files' | 'folders' }
  | { operation: 'page'; id: string; offset: number }
  | { operation: 'cancel'; id: string }
  | { operation: 'evidence'; id: string; offset: number }
  | { operation: 'resume' }
  | { operation: 'review'; id: string }
  | { operation: 'review_rows'; id: string; indices: number[] }
  | { operation: 'start_import'; id: string; revision: number; offer_to_storage?: boolean }
  | { operation: 'import_status'; id?: string }
  | { operation: 'control_import'; id: string; revision: number; action: AudioImportAction }
  | { operation: 'review_edit'; id: string; revision: number; edit: AudioReviewEdit }
type Response = ScanPage | { kind: 'evidence'; items: ScanAssetEvidence[] } | { kind: 'started'; id: string } | { kind: 'cancelled' } | { kind: 'stopped' }
  | { kind: 'review'; draft: AudioReviewDraft; rows: AudioReviewFlag[] }
  | { kind: 'review_rows'; items: ScanRow[] }
  | { kind: 'import_status'; job: AudioImportJob | null }

export function localAudioScan(request: Request) {
  return invoke<Response>('local_audio_scan', { request })
}
