import type { AudioSnapshot, CollectionListeningContext } from './audio'
import type { CatalogTrack } from './catalog'
import type { SourceAction } from './source-settings'
import { invoke } from './invoke'

export type MusicProvider = 'youtube' | 'soundcloud' | 'hitmos_fm' | 'bandcamp' | 'netease' | 'flacora' | 'monochrome'
export type MusicSearchProvider = MusicProvider | 'youtube_music' | 'youtube_music_album'
export interface ExternalTrack {
  provider: MusicProvider
  external_id: string
  title: string
  channel: string | null
  artists?: string[]
  duration_ms: number | null
}

export interface MusicTraceTrack {
  title: string
  artist: string
  duration_ms: number | null
}

export function searchMusic(provider: MusicSearchProvider, query: string, playbackGeneration?: number, traceTrack?: MusicTraceTrack, expectedTitles?: string[], operation?: SourceAction): Promise<ExternalTrack[]> {
  return invoke('search_music', { provider, query, ...(operation ? { operation } : {}), ...(playbackGeneration === undefined ? {} : { playbackGeneration }), ...(traceTrack ? { traceTrack } : {}), ...(expectedTitles?.length ? { expectedTitles } : {}) })
}

export function checkMusicSource(track: ExternalTrack, background = false, traceTrack?: MusicTraceTrack, operation?: SourceAction): Promise<boolean> {
  return invoke('check_music_source', { ...(operation ? { operation } : {}), provider: track.provider, externalId: track.external_id, ...(background ? { background: true } : {}), ...(traceTrack ? { traceTrack } : {}) })
}

export function reportMusicResolution(provider: MusicSearchProvider, candidates: number, matched: number, accepted: boolean): Promise<void> {
  return invoke('report_music_resolution', { provider, candidates, matched, accepted })
}

export function authorizeStorageMonochrome(): Promise<void> {
  return invoke('monochrome_authorize_storage')
}

export interface SourceMatch {
  external_key: string
  recording: CatalogTrack
}

export function lookupMusicSources(provider: MusicProvider, externalKeys: string[]): Promise<SourceMatch[]> {
  return invoke('lookup_music_sources', { provider, externalKeys })
}

export function openExternalAudio(
  track: ExternalTrack, generation?: number, context?: CollectionListeningContext,
  preview?: { expected_ms: number; actual_ms: number; title: string },
): Promise<AudioSnapshot | null> {
  return invoke('audio_open_external', {
    provider: track.provider, externalId: track.external_id, title: track.title, durationMs: track.duration_ms,
    ...(generation === undefined ? {} : { generation }),
    ...(context ? { context } : {}),
    ...(preview ? { preview } : {}),
  })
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

export function prefetchCatalogSource(recordingId: string, generation: number, allowSearch = true): Promise<boolean> {
  return invoke('audio_prefetch_catalog_source', { recordingId, generation, ...(allowSearch ? {} : { allowSearch: false }) })
}

export function openCatalogSource(recordingId: string, generation?: number, searchUnregistered?: boolean, context?: CollectionListeningContext): Promise<AudioSnapshot | null> {
  return invoke('audio_open_catalog_source', {
    recordingId,
    ...(generation === undefined ? {} : { generation }),
    ...(searchUnregistered ? { searchUnregistered: true } : {}),
    ...(context ? { context } : {}),
  })
}

export interface ExternalDisplayMetadata {
  title: string
  artist: string
  discovery_id?: string
  artist_id?: string
  album_id?: string | null
  album: string | null
  artwork_url: string | null
  artist_artwork_url?: string | null
  cover_data?: string | null
}

export function requestExternalAction(track: ExternalTrack, action: 'like' | 'download' | 'download_youtube' | 'download_youtube_ignore_duration', metadata?: ExternalDisplayMetadata): Promise<void> {
  return invoke('request_external_action', {
    provider: track.provider,
    externalId: track.external_id,
    title: track.title,
    durationMs: track.duration_ms,
    action,
    ...(metadata ? { metadata } : {}),
  })
}

export function requestExternalPlaylist(track: ExternalTrack, playlistId: string, operationId: string): Promise<void> {
  return invoke('request_external_playlist', {
    input: {
      provider: track.provider,
      external_id: track.external_id,
      title: track.title,
      duration_ms: track.duration_ms,
      playlist_id: playlistId,
      operation_id: operationId,
    },
  })
}
