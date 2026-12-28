import { invoke } from './invoke'

export interface AndroidPlaybackEntry {
  id: string
  recording_id: string
  title: string
  artist: string
  duration_ms: number
}

export interface AndroidPlaybackSnapshot {
  loaded: boolean
  queue_id: string
  revision: number
  sequence: number
  size: number
  current: AndroidPlaybackEntry | null
  position_ms: number
  duration_ms: number
  playing: boolean
  play_when_ready: boolean
  buffering: boolean
  shuffle: boolean
  repeat: 0 | 1 | 2
  error: string | null
  items: AndroidPlaybackEntry[]
  next_offset: number | null
}

export type AndroidPlaybackSource =
  | { source: 'single', recording_id: string }
  | { source: 'catalog' }
  | { source: 'liked' }
  | { source: 'downloaded' }
  | { source: 'playlist', playlist_id: string }
  | { source: 'release', release_id: string, recording_ids?: string[] }
  | { source: 'artist', artist_id: string }
  | { source: 'personal', recording_ids: string[], collection_id: string, context_kind: 'radio' | 'mix' | 'weekly' | 'thematic' | 'acoustic' | 'discovery' | 'forgotten' }

export type AndroidPlaybackControl =
  | { action: 'play' | 'pause' | 'next' | 'previous' }
  | { action: 'seek', position_ms: number }
  | { action: 'shuffle', enabled: boolean }
  | { action: 'repeat', mode: 0 | 1 | 2 }
  | { action: 'select', entry_id: string }
  | { action: 'play_next' | 'append', recording_id: string }

/** Android only: native MediaController snapshots and typed commands. */
export const androidPlayback = {
  snapshot: (offset = 0, limit = 50) => invoke<AndroidPlaybackSnapshot>('android_playback_snapshot', { offset, limit }),
  queue: (source: AndroidPlaybackSource, shuffle = false, startRecordingId?: string) => invoke<AndroidPlaybackSnapshot>('android_playback_queue', { source, shuffle, startRecordingId: startRecordingId ?? null }),
  control: (control: AndroidPlaybackControl) => invoke<AndroidPlaybackSnapshot>('android_playback_control', { control }),
}
