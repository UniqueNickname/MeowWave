import type { DiscoveryResult } from './discovery'
import { invoke } from './invoke'

export interface AndroidArtist {
  id: string
  name: string
}

export interface AndroidRelease {
  id: string
  discovery_id?: string
  group_id: string
  title: string
  artists: AndroidArtist[]
  type: string
  release_date?: string
}

export interface AndroidTrack {
  id: string
  title: string
  artists: AndroidArtist[]
  duration_ms?: number
  disc?: number
  position?: number
  albumProviderId?: string
  providerId?: string
  metadata?: { release_id?: string, album_title?: string }
}

export type AndroidSearchItem =
  | { kind: 'artist', artist: AndroidArtist }
  | { kind: 'release', release: AndroidRelease }
  | { kind: 'recording', recording: AndroidTrack }

export interface AndroidBrowsePage<T> {
  items: T[]
  has_more: boolean
  next_cursor?: string | null
}

type Read =
  | { action: 'search', query: string, cursor: string | null, limit: number }
  | { action: 'artist' | 'release' | 'discography' | 'import_album' | 'import_track' | 'import_album_recordings', id: string }
  | { action: 'album_page', id: string, offset: number }
  | { action: 'artist_releases' | 'artist_tracks' | 'release_tracks', id: string, cursor: string | null, limit: number }
  | { action: 'album_artwork', artist_id: string, id: string }
  | { action: 'artwork', kind: 'artist' | 'release' | 'recording', id: string, local_only: boolean }

function read<T>(browse: Read) { return invoke<T>('android_browse', { browse }) }

/** Fixed, authenticated metadata reads. Audio remains the separate Storage-only service. */
export const androidBrowse = {
  search: (query: string, cursor: string | null = null) => read<AndroidBrowsePage<AndroidSearchItem>>({ action: 'search', query, cursor, limit: 30 }),
  artist: (id: string) => read<AndroidArtist>({ action: 'artist', id }),
  release: (id: string) => read<AndroidRelease>({ action: 'release', id }),
  discography: (id: string) => read<DiscoveryResult>({ action: 'discography', id }),
  importAlbum: (id: string) => read<AndroidRelease>({ action: 'import_album', id }),
  albumPage: (id: string, offset: number) => read<DiscoveryResult>({ action: 'album_page', id, offset }),
  importAlbumRecordings: (id: string) => read<AndroidTrack[]>({ action: 'import_album_recordings', id }),
  importTrack: (id: string) => read<AndroidTrack>({ action: 'import_track', id }),
  artistReleases: (id: string, cursor: string | null = null) => read<AndroidBrowsePage<AndroidRelease>>({ action: 'artist_releases', id, cursor, limit: 30 }),
  artistTracks: (id: string, cursor: string | null = null) => read<AndroidBrowsePage<AndroidTrack>>({ action: 'artist_tracks', id, cursor, limit: 30 }),
  releaseTracks: (id: string, cursor: string | null = null) => read<AndroidBrowsePage<AndroidTrack>>({ action: 'release_tracks', id, cursor, limit: 30 }),
  albumArtwork: (artistId: string, id: string) => read<{ artwork: string | null, retry_after?: number }>({ action: 'album_artwork', artist_id: artistId, id }),
  artwork: (kind: 'artist' | 'release' | 'recording', id: string, localOnly = false) => read<{ artwork: string | null, retry_after?: number }>({ action: 'artwork', kind, id, local_only: localOnly }),
}
