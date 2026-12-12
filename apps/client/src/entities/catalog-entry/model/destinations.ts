import type { CatalogArtist, CatalogDestination, CatalogTrack, DiscoveryDestination } from '../../../shared/platform/catalog'

export function artistDestination(artist: CatalogArtist): CatalogDestination | DiscoveryDestination {
  return artist.discovery_id
    ? { kind: 'discovery', scope: 'artist', id: artist.discovery_id, title: artist.name, artwork: artist.artwork }
    : { kind: 'artist', id: artist.id, title: artist.name }
}

export function trackAlbumDestination(track: CatalogTrack): CatalogDestination | DiscoveryDestination | undefined {
  const metadata = track.metadata
  if (!metadata?.album_title) return undefined
  if (metadata.discovery_album_id) return {
    kind: 'discovery', scope: 'release', id: metadata.discovery_album_id, title: metadata.album_title, artwork: metadata.artwork_url,
  }
  if (metadata.release_id) return { kind: 'release', id: metadata.release_id, title: metadata.album_title }
}
