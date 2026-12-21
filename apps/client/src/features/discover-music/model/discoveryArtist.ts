import type { CatalogNavigationDestination, DiscoveryArtist, DiscoveryResult } from '../../../shared/platform'

export function artistProvider(id?: string | null) {
  if (id?.startsWith('bc-b-')) return 'Bandcamp'
  if (id?.startsWith('ne-b-')) return 'NetEase Cloud Music'
  if (id?.startsWith('mc-b-')) return 'Monochrome'
  return id ? 'Deezer' : undefined
}

export function artistSources(artist: DiscoveryArtist, result: DiscoveryResult) {
  const root = result.canonical_artists?.[artist.id]
  const keys = root
    ? Object.entries(result.canonical_artists ?? {}).filter(([, id]) => id === root).map(([key]) => key)
    : [artist.id]
  return [...new Set(keys.map(artistProvider))].filter(Boolean).join(' · ')
}

export function discoveryArtistDestination(
  artist: DiscoveryArtist, result: DiscoveryResult, artwork?: string | null,
): CatalogNavigationDestination {
  const id = result.canonical_artists?.[artist.id]
  return id
    ? { kind: 'artist', id, title: artist.name }
    : { kind: 'discovery', scope: 'artist', id: artist.id, title: artist.name, artwork }
}
