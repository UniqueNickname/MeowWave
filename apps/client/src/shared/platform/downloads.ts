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

export function startDownload(recordingId: string, authorized: boolean): Promise<void> {
  return invoke('download_start', { recordingId, authorized })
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
