import type { AudioSnapshot, CollectionListeningContext } from './audio'
import { Channel, invoke } from '@tauri-apps/api/core'

export type DownloadPhase = 'resolving' | 'downloading' | 'verifying' | 'committing' | 'ready' | 'canceled' | 'failed'

export interface DurationMismatch {
  expected_ms: number
  actual_ms: number
  tolerance_ms: number
}

// Native errors retain their stable code. Older clients/rows may have only the code.
export function decodeDownloadError(value: unknown): { error: string | null; duration_mismatch?: DurationMismatch } {
  if (typeof value === 'string') {
    if (!value.startsWith('{')) return { error: value }
    try {
      return decodeDownloadError(JSON.parse(value))
    } catch {
      return { error: value }
    }
  }
  if (value && typeof value === 'object' && 'code' in value && typeof value.code === 'string') {
    const detail = value as Partial<DurationMismatch>
    const { expected_ms, actual_ms, tolerance_ms } = detail
    if (value.code === 'DOWNLOAD_IDENTITY_MISMATCH' && typeof expected_ms === 'number' && typeof actual_ms === 'number'
      && typeof tolerance_ms === 'number' && Number.isSafeInteger(expected_ms) && expected_ms > 0
      && Number.isSafeInteger(actual_ms) && Number.isSafeInteger(tolerance_ms) && tolerance_ms >= 0) {
      return { error: value.code, duration_mismatch: { expected_ms, actual_ms, tolerance_ms } }
    }
    return { error: value.code }
  }
  return { error: null }
}

export interface DownloadStatus {
  recording_id: string
  phase: DownloadPhase
  bytes: number
  error: string | null
  duration_mismatch?: DurationMismatch
}

export interface DownloadItem {
  recording_id: string
  title: string
  size_bytes: number
  duration_ms: number
  saved_at?: number
  artist?: string | null
  version_kind?: string | null
  album?: string | null
  artwork_key?: string | null
  artist_artwork_url?: string | null
  recovery_query?: string | null
  identity_keys?: string[]
  discovery_track_id?: string | null
  discovery_artist_id?: string | null
  discovery_album_id?: string | null
}

export function startDownload(recordingId: string, youtubeId?: string): Promise<void> {
  return invoke('download_start', { recordingId, ...(youtubeId ? { youtubeId } : {}) })
}

export async function readDownloadStatus(): Promise<DownloadStatus | null> {
  const status = await invoke<DownloadStatus | null>('download_status')
  return status ? { ...status, ...decodeDownloadError(status.error) } : null
}

export function cancelDownload(recordingId: string): Promise<boolean> {
  return invoke('download_cancel', { recordingId })
}

export function removeDownload(recordingId: string): Promise<void> {
  return invoke('download_remove', { recordingId })
}

export function readDownloadInventoryRevision(): Promise<string> {
  return invoke('download_inventory_revision')
}

export function readDownloads(): Promise<DownloadItem[]> {
  return invoke('download_list')
}

export function openManagedAudio(recordingId: string, generation?: number, context?: CollectionListeningContext): Promise<AudioSnapshot | null> {
  return invoke('audio_open_managed', { recordingId, ...(generation === undefined ? {} : { generation }), ...(context ? { context } : {}) })
}

export interface AutoDownloadPolicy {
  enabled: boolean
  max_managed_bytes: number
  reserve_free_bytes: number
}

export interface AutoDownloadSettings extends AutoDownloadPolicy {
  used_bytes: number
  storage_directory: string
  storage_directory_available: boolean
  storage_root: string | null
  migration_cleanup_pending?: boolean
}

export function readAutoDownloadPolicy(): Promise<AutoDownloadSettings> {
  return invoke('auto_download_policy')
}

export function setAutoDownloadPolicy(policy: AutoDownloadPolicy): Promise<AutoDownloadPolicy> {
  return invoke('set_auto_download_policy', { policy })
}

export interface QueuedDownload {
  operation_id: string
  recording_id: string | null
  title: string
  artist?: string | null
  album?: string | null
  artwork_key?: string | null
  phase: 'syncing' | 'queued' | 'resolving' | 'retry'
  error: string | null
  duration_mismatch?: DurationMismatch
  source_key?: string | null
  discovery_id?: string | null
  duration_ms?: number | null
}

export function isDownloadSourceError(error: string | null | undefined): boolean {
  return ['EXTERNAL_SOURCE_MISSING', 'EXTERNAL_PROVIDER_UNAVAILABLE', 'EXTERNAL_AUDIO_UNAVAILABLE',
    'DOWNLOAD_IDENTITY_MISMATCH', 'AUDIO_FORMAT_UNSUPPORTED'].includes(error ?? '')
}

export function isPendingDownload(item: QueuedDownload): boolean {
  return item.phase !== 'retry' && !item.error
}

export function retryDownload(operationId: string): Promise<boolean> {
  return invoke('download_retry', { operationId })
}

export async function readDownloadQueue(): Promise<QueuedDownload[]> {
  const rows = await invoke<QueuedDownload[]>('download_queue')
  return (rows ?? []).map(row => ({ ...row, ...decodeDownloadError(row.error) }))
}

export interface DirectoryProgress {
  phase: 'copying' | 'finishing'
  files_done: number
  files_total: number
  bytes_done: number
  bytes_total: number
}

export function setDownloadDirectory(root: string | null, onProgress: (progress: DirectoryProgress) => void): Promise<AutoDownloadSettings> {
  const progress = new Channel<DirectoryProgress>()
  progress.onmessage = onProgress
  return invoke('set_download_directory', { root, progress })
}

export function discardDownload(operationId: string): Promise<boolean> {
  return invoke('download_discard', { operationId })
}

export function readPlaylistDownloadEnabled(playlistId: string): Promise<boolean> {
  return invoke('playlist_download_enabled', { playlistId })
}

export function setPlaylistDownloadEnabled(playlistId: string, enabled: boolean): Promise<boolean> {
  return invoke('set_playlist_download_enabled', { playlistId, enabled })
}

export interface LyricsLibraryStatus {
  last_failure?: WorkTrack | null
  total: number
  found: number
  missing: number
  pending: number
  retry?: number
  timing_samples?: number
  average_lookup_ms?: number | null
  estimated_remaining_ms?: number | null
  tracks?: WorkTrack[]
}

export function readLyricsLibraryStatus(): Promise<LyricsLibraryStatus> {
  return invoke('lyrics_library_status')
}

export function markLyricsMissing(recordingId: string): Promise<void> {
  return invoke('lyrics_mark_missing', { recordingId })
}

export async function retryMissingLyrics(): Promise<void> {
  await invoke('lyrics_retry_missing')
  window.dispatchEvent(new Event('meowwave:lyrics-retry'))
}

export interface WorkTrack {
  recording_id: string
  phase: string
  last_error?: string | null
  failures?: number
}

export interface EmbeddingAnalysisStatus {
  phase: string
  recording_id: string | null
  total: number
  complete: number
  retry: number
  model_known: boolean
  parallelism: number
  active_count: number
  analyzing_count: number
  server_limit: number | null
  timing_samples: number
  average_analysis_ms: number | null
  estimated_remaining_ms: number | null
  tracks: WorkTrack[]
}

export function readEmbeddingAnalysisStatus(): Promise<EmbeddingAnalysisStatus> {
  return invoke('embedding_analysis_status')
}

export function setEmbeddingParallelism(parallelism: number): Promise<void> {
  return invoke('set_embedding_parallelism', { parallelism })
}
