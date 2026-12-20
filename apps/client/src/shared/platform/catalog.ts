import type { components } from '@meowwave/api-client'
import type { ExternalTrack } from './music'
import { isTauri } from '@tauri-apps/api/core'
import { invokeCollectionRead } from './collectionRead'
import { invoke } from './invoke'

export type CatalogArtist = Pick<components['schemas']['Artist'], 'id' | 'name' | 'discovery_id' | 'artwork'>
export type TrackMetadata = components['schemas']['TrackMetadata'] & {
  // Profile-local evidence only; never manufacture a canonical artist ID.
  artist_label?: string
  discovery_artist_id?: string
}
type Artist = CatalogArtist
export type CatalogTrack = Pick<components['schemas']['Track'], 'id' | 'title' | 'duration_ms' | 'version_kind' | 'disc' | 'position' | 'track_number'> & {
  artists: Artist[]
  metadata?: TrackMetadata
  like?: { active: boolean; pending: boolean; conflict: boolean }
}

export type CatalogFilter = 'recording' | 'artist' | 'release'
export interface CatalogDestination { kind: 'artist' | 'release'; id: string; title: string; groupId?: string; artist?: string; artistCredits?: CatalogArtist[]; year?: string }
export interface DiscoveryDestination { kind: 'discovery'; scope: 'artist' | 'release'; id: string; title: string; artwork?: string | null; artworkResolved?: boolean }
export interface LocalCatalogDestination {
  kind: 'local_entity'
  scope: CatalogFilter
  id: string
  title: string
  year?: string
  display?: LocalCatalogHit
  linkedArtist?: DiscoveryDestination
}
export type CatalogNavigationDestination = CatalogDestination | DiscoveryDestination | LocalCatalogDestination
export function localCatalogDestination(hit: LocalCatalogHit): LocalCatalogDestination {
  return { kind: 'local_entity', scope: hit.entity, id: hit.external_id, title: hit.title }
}
export type CatalogView = { kind: 'recent' | 'liked' } | { kind: 'search'; query: string; filter?: CatalogFilter } | CatalogNavigationDestination
export type LocalCatalogView = Exclude<CatalogView, DiscoveryDestination> | { kind: 'saved_albums' } | { kind: 'offline_artist_albums'; id: string }
type DeviceReport = Omit<components['schemas']['Availability'], 'recording_id'>
export type LocalCatalogHit = components['schemas']['LocalCatalogHit']
export type SnapshotStatus = 'ready' | 'disabled' | 'unavailable'
export type CatalogEntry =
  | { kind: 'recording'; recording: CatalogTrack; device_reports?: DeviceReport[] }
  | { kind: 'artist'; artist: Artist }
  | { kind: 'release'; release: Pick<components['schemas']['Release'], 'id' | 'title'> & { artists: Artist[]; group_id?: string; type?: string; release_date?: string; discovery_id?: string; discovery_artwork?: string; saved_at?: string } }

export type CatalogSearchEntry = CatalogEntry | { kind: 'catalog_only'; entry: LocalCatalogHit }

interface CatalogPage<T> {
  items: T[]
  next_cursor: string | null
  release?: Extract<CatalogEntry, { kind: 'release' }>['release']
  cached: boolean
  likes_pending?: boolean
  snapshot_status?: SnapshotStatus
  suggested_query?: string
  device_snapshot?: boolean
  catalog_entity?: LocalCatalogHit
}

export function readCatalogPage(view: LocalCatalogView, cursor: string | null, localOnly = false, signal?: AbortSignal): Promise<CatalogPage<CatalogEntry>> {
  const request = 'id' in view ? { kind: view.kind, id: view.id } : view
  return invokeCollectionRead('catalog_page', { view: request, cursor, ...(localOnly ? { localOnly } : {}) }, signal)
}


export function readLocalCatalogEntity(view: LocalCatalogDestination, cursor: string | null, localOnly = false, signal?: AbortSignal): Promise<CatalogPage<CatalogSearchEntry>> {
  const { scope, id } = view
  return invokeCollectionRead('catalog_page', { view: { kind: 'local_entity', scope, id }, cursor, ...(localOnly ? { localOnly } : {}) }, signal)
}

export function readCatalogSearchPage(view: Extract<CatalogView, { kind: 'search' }>, cursor: string | null, localOnly = false, signal?: AbortSignal): Promise<CatalogPage<CatalogSearchEntry>> {
  return invokeCollectionRead('catalog_page', { view: { ...view, seed: true }, cursor, ...(localOnly ? { localOnly } : {}) }, signal)
}

export function resolveLocalRecording(externalId: string, intent: 'like' | 'playlist' | 'download' | 'history'): Promise<CatalogTrack> {
  return invoke('resolve_local_recording', { externalId, intent })
}

export function readCatalogMetadata(recordingIds: string[]): Promise<Record<string, CatalogTrack>> {
  return invoke('catalog_metadata', { recordingIds })
}

export function readPlayerRecording(recordingId?: string, source?: ExternalTrack): Promise<CatalogTrack | null> {
  return invoke('player_recording', {
    recordingId,
    source: source ? { provider: source.provider, external_key: source.external_id } : undefined,
  })
}

export type DiscoveryTrackState =
  | { kind: 'known'; recording: CatalogTrack }
  | { kind: 'missing' | 'ambiguous' | 'unavailable' }

export function readDiscoveryTrackStates(discoveryIds: string[]): Promise<Record<string, DiscoveryTrackState>> {
  return invoke('discovery_track_states', { discoveryIds })
}

export function queueDiscoveryLike(discoveryId: string): Promise<string | null> {
  return invoke('queue_discovery_like', { discoveryId })
}

export function readDiscoveryRecording(discoveryId: string): Promise<CatalogTrack | null> {
  return invoke('player_recording', { discoveryId })
}

export function readCatalogArtwork(kind: 'artist' | 'recording' | 'release', id: string, fullSize = false, localOnly = false): Promise<string | null> {
  if (!isTauri()) return Promise.resolve(null)
  return invoke('catalog_artwork', { kind, id, fullSize, ...(localOnly ? { localOnly } : {}) })
}

export interface SavedAlbumState {
  active: boolean
  pending: boolean
  conflict: boolean
}

export function readSavedAlbum(groupId: string): Promise<SavedAlbumState> {
  return invoke('saved_album_state', { groupId })
}

export function setSavedAlbum(groupId: string, active: boolean, operationId: string): Promise<SavedAlbumState> {
  return invoke('set_saved_album', { groupId, active, operationId })
}

export interface MetadataCandidate {
  id: string
  title: string
  length?: number | null
  disambiguation: string
  'artist-credit': { name: string; artist?: { id: string; name: string } }[]
  releases: {
    id: string
    title: string
    date?: string | null
    status?: string | null
    'artist-credit'?: { name: string; artist?: { id: string; name: string } }[]
    'release-group'?: { id?: string; 'primary-type'?: string | null; 'first-release-date'?: string | null } | null
  }[]
}

export interface MetadataSearchResult {
  data: { recordings: MetadataCandidate[]; count?: number; offset?: number } | null
  stale: boolean
}

export function searchMetadata(query: string, filter?: CatalogFilter, artist?: string, offset?: number): Promise<MetadataSearchResult> {
  return invoke('metadata_search', { query, filter, ...(artist ? { artist } : {}), ...(offset === undefined ? {} : { offset }) })
}

export function importMetadataRelease(mbid: string, collectionImport = false): Promise<{ id: string; title: string; group_id?: string; type?: string }> {
  return invoke('metadata_import_release', { mbid, ...(collectionImport ? { collectionImport } : {}) })
}

export type ArtistIdentity = Omit<components['schemas']['ArtistIdentity'], 'discovery_id' | 'artwork'> & {
  discovery_id?: string | null
  artwork?: string | null
  followed_at?: string
}

export function readFollowedArtists(): Promise<ArtistIdentity[]> {
  return invoke('followed_artists')
}

export function readFollowedArtist(artistId: string, discovery: boolean): Promise<SavedAlbumState> {
  return invoke('followed_artist_state', { artistId, discovery })
}

export function setFollowedArtist(artistId: string, discovery: boolean, title: string, active: boolean, operationId: string): Promise<SavedAlbumState> {
  return invoke('set_followed_artist', { artistId, discovery, title, active, operationId })
}

export function readDiscoveryAlbum(albumId: string): Promise<SavedAlbumState> {
  return invoke('discovery_album_state', { albumId })
}

export function setDiscoveryAlbum(albumId: string, active: boolean, operationId: string): Promise<SavedAlbumState> {
  return invoke('set_discovery_album', { albumId, active, operationId })
}

export function releaseDestination(release: Extract<CatalogEntry, { kind: 'release' }>['release'], artwork?: string | null): CatalogDestination | DiscoveryDestination {
  if (release.discovery_id) return { kind: 'discovery', scope: 'release', id: release.discovery_id, title: release.title, artwork }
  return { kind: 'release', id: release.id, title: release.title, groupId: release.type === 'album' ? release.group_id : undefined, artist: release.artists.map(artist => artist.name).join(', '), artistCredits: release.artists, year: release.release_date?.slice(0, 4) }
}
