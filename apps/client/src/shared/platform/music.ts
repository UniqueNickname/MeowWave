import type { AudioSnapshot } from './audio'
import { invoke } from '@tauri-apps/api/core'

export type MusicProvider = 'youtube'
export interface ExternalTrack {
  provider: MusicProvider
  external_id: string
  title: string
  channel: string | null
  duration_ms: number | null
}

export function searchMusic(provider: MusicProvider, query: string): Promise<ExternalTrack[]> {
  return invoke('search_music', { provider, query })
}

export function openExternalAudio(track: ExternalTrack, authorized: boolean): Promise<AudioSnapshot | null> {
  return invoke('audio_open_external', { provider: track.provider, externalId: track.external_id, title: track.title, authorized })
}
