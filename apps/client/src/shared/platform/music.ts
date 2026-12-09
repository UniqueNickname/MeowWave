import type { AudioSnapshot } from './audio'
import type { CatalogTrack } from './catalog'
import { invoke } from '@tauri-apps/api/core'

export type MusicProvider = 'youtube'
export type MusicSearchProvider = 'youtube' | 'youtube_music'
export interface ExternalTrack {
  provider: MusicProvider
  external_id: string
  title: string
  channel: string | null
  duration_ms: number | null
}

export function searchMusic(provider: MusicSearchProvider, query: string): Promise<ExternalTrack[]> {
  return invoke('search_music', { provider, query })
}

export interface SourceMatch {
  external_key: string
  recording: CatalogTrack
}

export function lookupMusicSources(provider: MusicProvider, externalKeys: string[]): Promise<SourceMatch[]> {
  return invoke('lookup_music_sources', { provider, externalKeys })
}

export function openExternalAudio(track: ExternalTrack, authorized: boolean): Promise<AudioSnapshot | null> {
  return invoke('audio_open_external', { provider: track.provider, externalId: track.external_id, title: track.title, authorized })
}

export interface ExternalPublication {
  title: string
  artists: string[]
  duration_ms?: number
  version_kind: string
  source: { provider: MusicProvider; external_key: string }
}

export function publishExternalRecording(input: ExternalPublication, operationId: string): Promise<CatalogTrack> {
  return invoke('publish_external_recording', { input, operationId })
}

export function openCatalogSource(recordingId: string, authorized: boolean): Promise<AudioSnapshot | null> {
  return invoke('audio_open_catalog_source', { recordingId, authorized })
}
