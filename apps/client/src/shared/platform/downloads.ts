import type { AudioSnapshot } from './audio'
import { invoke } from '@tauri-apps/api/core'

export type DownloadPhase = 'resolving' | 'downloading' | 'verifying' | 'committing' | 'ready' | 'canceled' | 'failed'

export interface DownloadStatus {
  recording_id: string
  phase: DownloadPhase
  bytes: number
  error: string | null
}

export interface DownloadItem {
  recording_id: string
  title: string
  size_bytes: number
  duration_ms: number
}

export function startDownload(recordingId: string): Promise<void> {
  return invoke('download_start', { recordingId })
}

export function readDownloadStatus(): Promise<DownloadStatus | null> {
  return invoke('download_status')
}

export function cancelDownload(recordingId: string): Promise<boolean> {
  return invoke('download_cancel', { recordingId })
}

export function readDownloads(): Promise<DownloadItem[]> {
  return invoke('download_list')
}

export function openManagedAudio(recordingId: string): Promise<AudioSnapshot | null> {
  return invoke('audio_open_managed', { recordingId })
}

export interface AutoDownloadPolicy {
  enabled: boolean
  max_managed_bytes: number
  reserve_free_bytes: number
}

export function readAutoDownloadPolicy(): Promise<AutoDownloadPolicy> {
  return invoke('auto_download_policy')
}

export function setAutoDownloadPolicy(policy: AutoDownloadPolicy): Promise<AutoDownloadPolicy> {
  return invoke('set_auto_download_policy', { policy })
}
