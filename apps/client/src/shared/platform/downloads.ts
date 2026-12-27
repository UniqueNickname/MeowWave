import type { AudioSnapshot, CollectionListeningContext } from './audio'
import type { MusicProvider } from './music'
import { Channel } from '@tauri-apps/api/core'
import { invoke } from './invoke'

export { beginProfileMove, endProfileMove } from './invoke'

export type DownloadPhase = 'resolving' | 'waiting' | 'downloading' | 'verifying' | 'committing' | 'ready' | 'canceled' | 'failed'

export type DownloadProvider = MusicProvider | 'vk_music'

export type DownloadAttempt =
  | { kind: 'provider'; provider: DownloadProvider }
  | { kind: 'storage_provider'; provider: MusicProvider; stage: 'searching' | 'downloading' | 'verifying' | 'transferring' }
  | { kind: 'storage' | 'local_import' }

export interface DownloadFileDetails {
  delivery: 'direct' | 'storage' | 'local_import' | 'manual' | 'client_fallback' | null
  declared_import_origin?: string
  local_file?: boolean
  legacy_provider?: 'youtube' | 'soundcloud' | 'hitmos_fm'
  origin: {
    provider: DownloadProvider
    method: 'provider_download' | 'manual_selection' | 'manual_edit'
    confidence: 'verified_descriptor' | 'client_reported'
    source_url: string | null
  } | null
  audio: {
    container: string
    codec: string
    bitrate: number | null
    sample_rate: number | null
    bit_depth?: number | null
  } | null
}

export interface DownloadStatus {
  recording_id: string
  phase: DownloadPhase
  attempt?: DownloadAttempt
  deferred?: boolean
  bytes: number
  error: string | null
}

export interface DownloadItem {
  content_id?: string
  recording_id: string
  asset_id?: string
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
  file_details?: DownloadFileDetails | null
}

export function requestStorageDownloads(recordingIds: string[]): Promise<void> {
  return invoke('request_storage_downloads', { recordingIds })
}

export function queueDiscoveryDownload(discoveryId: string, youtubeId?: string, ignoreDuration = false): Promise<string> {
  return invoke('queue_discovery_download', { discoveryId, ...(youtubeId ? { youtubeId, ignoreDuration } : {}) })
}

export function startDownload(recordingId: string, youtubeId?: string, ignoreDuration = false): Promise<void> {
  return invoke('download_start', { recordingId, ...(youtubeId ? { youtubeId, ...(ignoreDuration ? { ignoreDuration: true } : {}) } : {}) })
}

export function upgradeDownload(recordingId: string): Promise<void> {
  return invoke('download_start', { recordingId, upgrade: true })
}

export function importDownloadFile(item: QueuedDownload, vkAudioId?: string): Promise<string | null> {
  return invoke('download_import_file', {
    ...(vkAudioId ? { vkAudioId } : {}),
    request: {
      recording_id: item.recording_id,
      discovery_id: item.discovery_id ?? null,
      title: item.title,
      artist: item.artist ?? null,
      album: item.album ?? null,
      duration_ms: item.duration_ms ?? null,
    },
  })
}

export async function readDownloadStatus(): Promise<DownloadStatus | null> {
  const status = await invoke<DownloadStatus | null>('download_status')
  // Older native clients report the Storage polling timeout as a failure even
  // though the shared job remains queued. It is not a terminal download error.
  if (status && isStorageDownloadWaiting(status.error)) return { ...status, phase: 'waiting', error: null, deferred: true }
  return status
}

export function cancelAllDownloads(): Promise<void> {
  return invoke('download_cancel_all')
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

export interface DownloadInventorySnapshot {
  revision: string
  items?: DownloadItem[]
  unavailable_ids?: string[]
  preview_total?: number
}

export function readDownloadInventorySnapshot(knownRevision?: string, reconcile = false, preview = false): Promise<DownloadInventorySnapshot> {
  return invoke('download_inventory_snapshot', {
    ...(knownRevision === undefined ? {} : { knownRevision }),
    ...(reconcile ? { reconcile } : {}),
    ...(preview ? { preview } : {}),
  })
}

export function readPriorityDownloadedTracks(recordingIds: string[]): Promise<DownloadInventorySnapshot> {
  return invoke('download_inventory_snapshot', { recordingIds })
}

export function openManagedAudio(recordingId: string, generation?: number, context?: CollectionListeningContext): Promise<AudioSnapshot | null> {
  return invoke('audio_open_managed', { recordingId, ...(generation === undefined ? {} : { generation }), ...(context ? { context } : {}) })
}

export interface AutoDownloadPolicy {
  enabled: boolean
  auto_cleanup_enabled: boolean
  max_managed_bytes: number
  reserve_free_bytes: number
}

export interface AutoDownloadSettings extends AutoDownloadPolicy {
  used_bytes: number
  storage_directory: string
  storage_directory_available: boolean
  storage_root: string | null
  migration_cleanup_pending?: boolean
  profile_directory?: string
  device_id?: string
  legacy_audio_only?: boolean
  directory_migration_pending?: boolean
  directory_move_error?: string | null
  directory_migration_target?: string | null
}

export function readAutoDownloadPolicy(): Promise<AutoDownloadSettings> {
  return invoke('auto_download_policy')
}

export function setAutoDownloadPolicy(policy: AutoDownloadPolicy, expectedProfileDirectory?: string, expectedDeviceId?: string): Promise<AutoDownloadPolicy> {
  return invoke('set_auto_download_policy', { policy, ...(expectedProfileDirectory ? { expectedProfileDirectory } : {}), ...(expectedDeviceId ? { expectedDeviceId } : {}) })
}

export interface QueuedDownload {
  operation_id: string
  recording_id: string | null
  title: string
  artist?: string | null
  album?: string | null
  artwork_key?: string | null
  phase: 'syncing' | 'queued' | 'resolving' | 'committing' | 'retry' | 'waiting'
  error: string | null
  attempt?: DownloadAttempt
  progress_bytes?: number
  source_key?: string | null
  discovery_id?: string | null
  duration_ms?: number | null
}

export function isStorageDownloadWaiting(reason: unknown): boolean {
  const code = reason instanceof Error ? reason.message : reason
  return code === 'DOWNLOAD_STORAGE_WAITING' || code === 'DOWNLOAD_WAITING_FOR_SOURCE'
}

export function isDownloadSourceError(error: string | null | undefined): boolean {
  return ['EXTERNAL_SOURCE_MISSING', 'EXTERNAL_PROVIDER_UNAVAILABLE', 'EXTERNAL_YT_DLP_MISSING', 'EXTERNAL_AUDIO_UNAVAILABLE',
    'DOWNLOAD_IDENTITY_MISMATCH', 'DOWNLOAD_SOURCE_REVIEW_REQUIRED', 'EXTERNAL_PROVIDER_AUTHENTICATION_REQUIRED', 'MONOCHROME_AUTH_REQUIRED',
    'AUDIO_FORMAT_UNSUPPORTED'].includes(error ?? '')
}

export function isPendingDownload(item: QueuedDownload): boolean {
  return isStorageDownloadWaiting(item.error) || (item.phase !== 'retry' && !item.error)
}

export function retryDownload(operationId: string): Promise<boolean> {
  return invoke('download_retry', { operationId })
}

export async function readDownloadQueue(): Promise<QueuedDownload[]> {
  const queue = await invoke<QueuedDownload[]>('download_queue')
  if (!Array.isArray(queue)) return queue
  return queue.map((item) => {
    if (item.error === 'DOWNLOAD_WAITING_FOR_SOURCE') return { ...item, phase: 'retry', error: 'EXTERNAL_SOURCE_MISSING' }
    if (item.error === 'DOWNLOAD_STORAGE_WAITING') return { ...item, phase: 'waiting', error: null }
    return item
  })
}

export interface DirectoryProgress {
  phase: 'preparing' | 'copying' | 'verifying' | 'finishing'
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

export function restartForDirectoryMigration(): Promise<void> {
  return invoke('restart_for_directory_migration')
}

export function cancelDirectoryMigration(): Promise<AutoDownloadSettings> {
  return invoke('cancel_directory_migration')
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

