import { invoke } from './invoke'

export const androidAudioSources = ['monochrome', 'flacora', 'bandcamp', 'netease', 'hitmos_fm', 'soundcloud', 'youtube'] as const
export type AndroidAudioSource = typeof androidAudioSources[number]
export interface AndroidAudioSourceSettings {
  inherit_server: boolean
  order: AndroidAudioSource[]
  enabled: AndroidAudioSource[]
}
export interface AndroidAudioSourcePolicy {
  version: number
  rules: { source: AndroidAudioSource, operation: 'download', enabled: boolean, priority: number }[]
}
export interface AndroidAcquisition {
  accepted: boolean
  storage_ready?: boolean
  requested_sources: AndroidAudioSource[] | null
  diagnostics: {
    submission?: { accepted: boolean, source_preferences: AndroidAudioSource[] | null, status: string | null }
    status?: {job: {status: string, error_code?: string | null, provider?: AndroidAudioSource | null, stage?: string | null, bytes?: number | null} | null}
  } | null
  updated_at: number
}

export interface AndroidDownloadSettings {
  auto_liked: boolean
  wifi_only: boolean
  auto_cleanup: boolean
  quota_bytes: number
}

export interface AndroidUpgrade {
  state: 'queued' | 'downloading' | 'waiting_storage' | 'waiting_wifi' | 'retry' | 'complete' | 'not_better' | 'failed' | 'canceled'
  bytes: number
  size: number
  error: string | null
}

export interface AndroidDownloadRow {
  recording_id: string
  release_id?: string | null
  title: string
  artist: string
  state: 'queued' | 'downloading' | 'waiting_storage' | 'waiting_wifi' | 'retry' | 'ready' | 'failed' | 'canceled' | 'paused' | 'removing' | 'removing_auto'
  bytes: number
  size: number
  mime: string | null
  cover: string | null
  error: string | null
  upgrade?: AndroidUpgrade | null
  acquisition?: AndroidAcquisition | null
}

export interface AndroidDownloadSnapshot {
  items: AndroidDownloadRow[]
  settings: AndroidDownloadSettings
  source_settings?: AndroidAudioSourceSettings
  pending_count?: number
  ready_count: number
  saved_bytes: number
  total: number
  next_offset: number | null
}

export type AndroidDownloadControl =
  | { action: 'read', offset: number, limit: number }
  | { action: 'enqueue' | 'retry' | 'upgrade', recording_id: string, allow_metered: boolean }
  | { action: 'enqueue_playlist', playlist_id: string, allow_metered: boolean }
  | { action: 'enqueue_release', release_id: string, recording_ids?: string[], allow_metered: boolean }
  | { action: 'cancel_all' }
  | { action: 'cancel' | 'remove' | 'cancel_upgrade', recording_id: string }
  | ({ action: 'configure' } & AndroidDownloadSettings)
  | ({ action: 'configure_sources' } & AndroidAudioSourceSettings)

export const androidDownloads = {
  read: (offset = 0, limit = 30) => invoke<AndroidDownloadSnapshot>('android_download_control', { command: { action: 'read', offset, limit } }),
  sourcePolicy: () => invoke<AndroidAudioSourcePolicy>('android_download_control', { command: { action: 'source_policy' } }),
  control: (command: AndroidDownloadControl) => invoke<AndroidDownloadSnapshot>('android_download_control', { command }),
}
