import type { DiscoveryResult } from '../../../shared/platform'

export function guestReleaseIds(result: DiscoveryResult, artistRoot?: string) {
  const guests = new Set<string>()
  if (!artistRoot) return guests
  const root = (id: string) => result.canonical_artists?.[id] ?? id
  const edition = (id: string) => result.release_card_aliases?.[id] ?? id
  const own = new Set(result.albums.flatMap(album =>
    album.artist && root(album.artist.id) === artistRoot ? [edition(album.id)] : []))
  // A primary release can be hidden behind the preferred online alias.
  // The server lists exact primary release IDs even when the representative
  // uses a different provider's guest credit.
  for (const id of Object.keys(result.manual_release_merge_ids ?? {})) {
    if (edition(id) !== id) own.add(edition(id))
  }
  for (const track of result.tracks) {
    const album = track.album
    if (album?.artist && root(album.artist.id) !== artistRoot
      && !own.has(edition(album.id))
      && [track.artist, ...(track.contributors ?? [])].some(credit => root(credit.id) === artistRoot)) {
      guests.add(edition(album.id))
    }
  }
  return guests
}

export function artistReleaseGroups<T extends { id: string; type?: string | null; date?: string | null }>(
  albums: T[], guests: ReadonlySet<string>, aliases: Record<string, string> = {}, key: (album: T) => string = album => album.id,
) {
  const sorted = [...albums].sort((a, b) => (b.date ?? '').localeCompare(a.date ?? ''))
  const guest = (album: T) => guests.has(aliases[key(album)] ?? key(album))
  const own = sorted.filter(album => !guest(album))
  return [
    { label: 'artistAlbums' as const, items: own.filter(album => album.type === 'album') },
    { label: 'artistSingles' as const, items: own.filter(album => album.type === 'single' || album.type === 'ep') },
    { label: 'artistOtherReleases' as const, items: own.filter(album => !['album', 'single', 'ep'].includes(album.type ?? '')) },
    { label: 'artistGuestReleases' as const, items: sorted.filter(guest) },
  ]
}
