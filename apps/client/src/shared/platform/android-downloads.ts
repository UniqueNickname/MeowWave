import { invoke } from './invoke'

export interface AndroidDownloadSettings {
  auto_liked: boolean
  wifi_only: boolean
  auto_cleanup: boolean
  quota_bytes: number
}

export interface AndroidDownloadRow {
  recording_id: string
  title: string
  artist: string
  state: 'queued' | 'downloading' | 'waiting_storage' | 'waiting_wifi' | 'retry' | 'ready' | 'failed' | 'canceled' | 'paused' | 'removing' | 'removing_auto'
  bytes: number
  size: number
  mime: string | null
  cover: string | null
  error: string | null
}

export interface AndroidDownloadSnapshot {
  items: AndroidDownloadRow[]
  settings: AndroidDownloadSettings
  ready_count: number
  saved_bytes: number
  total: number
  next_offset: number | null
}

export type AndroidDownloadControl =
  | { action: 'read', offset: number, limit: number }
  | { action: 'enqueue' | 'retry', recording_id: string, allow_metered: boolean }
  | { action: 'enqueue_playlist', playlist_id: string, allow_metered: boolean }
  | { action: 'cancel' | 'remove', recording_id: string }
  | ({ action: 'configure' } & AndroidDownloadSettings)

export const androidDownloads = {
  read: (offset = 0, limit = 30) => invoke<AndroidDownloadSnapshot>('android_download_control', { command: { action: 'read', offset, limit } }),
  control: (command: AndroidDownloadControl) => invoke<AndroidDownloadSnapshot>('android_download_control', { command }),
}
