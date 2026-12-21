import type { components, operations } from '@meowwave/api-client'
import type { CatalogTrack } from './catalog'
import type { ExternalTrack } from './music'
import { invokeCollectionRead } from './collectionRead'
import { invoke } from './invoke'

export type DiscoveryArtist = components['schemas']['DiscoveryArtist']
export type DiscoveryAlbum = components['schemas']['DiscoveryAlbum']
export type DiscoveryTrack = components['schemas']['DiscoveryTrack']
export type DiscoveryResult = components['schemas']['DiscoveryResult'] & {
  manual_release_merge_ids?: Record<string, string>
  manual_release_merges?: { release_ids: [string, string] | string[]; retained_title_release_id: string; revision: number }[]
}
export type DiscoveryRequest = NonNullable<operations['discoverExternalCatalog']['parameters']['query']>

export function discoverCatalog(request: DiscoveryRequest, localOnly = false, signal?: AbortSignal): Promise<DiscoveryResult> {
  return invokeCollectionRead('catalog_discovery', { request, ...(localOnly ? { localOnly } : {}) }, signal)
}

function candidateKey(track: DiscoveryTrack) {
  return {
    id: track.id,
    artist: track.artist.name,
    title: track.title,
    duration_ms: track.duration_ms,
    ...(track.album?.title ? { album: track.album.title } : {}),
    ...(track.search_aliases?.length ? { search_aliases: track.search_aliases } : {}),
  }
}

export function matchDiscoveryCandidates(track: DiscoveryTrack, tracks: ExternalTrack[], reviewOnly = false): Promise<ExternalTrack[]> {
  return invoke('match_discovery_candidates', { candidate: candidateKey(track), tracks, ...(reviewOnly ? { reviewOnly } : {}) })
}

export function rememberDurationCandidates(track: DiscoveryTrack, tracks: ExternalTrack[]): Promise<number> {
  // Native review also recognizes ambiguous identity at the correct duration.
  const mismatches = tracks.filter(candidate => candidate.provider === 'youtube' && candidate.duration_ms != null)
  return mismatches.length ? invoke('remember_duration_candidates', { candidate: candidateKey(track), tracks: mismatches }) : Promise.resolve(0)
}

export function readDiscoverySource(track: DiscoveryTrack): Promise<ExternalTrack | null> {
  return invoke('discovery_source_hint', { candidate: candidateKey(track) })
}

export function rememberDiscoverySource(track: DiscoveryTrack, source: ExternalTrack): Promise<void> {
  return invoke('remember_discovery_source', {
    candidate: candidateKey(track),
    track: source,
    ...(track.artist.artwork ? { artistArtworkUrl: track.artist.artwork } : {}),
    ...(track.album ? { album: track.album.title, artworkUrl: track.album.artwork } : {}),
  })
}

export function importDiscoveryRecording(providerId: string, collectionImport = false): Promise<CatalogTrack> {
  return invoke('discovery_import_recording', { providerId, ...(collectionImport ? { collectionImport } : {}) })
}

export function readDiscoveryArtwork(url: string, localOnly = false): Promise<string | null> {
  return invoke('discovery_artwork', { url, ...(localOnly ? { localOnly } : {}) })
}
