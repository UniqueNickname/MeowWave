import type { CatalogEntry, CatalogTrack, DiscoveryAlbum, DiscoveryArtist, DiscoveryTrack, MetadataCandidate } from '../../../shared/platform'

type LocalArtist = Extract<CatalogEntry, { kind: 'artist' }>['artist']
type LocalRelease = Extract<CatalogEntry, { kind: 'release' }>['release']
export interface MetadataRelease {
  id: string
  title: string
  artistNames: string[]
  date?: string | null
  editionDate?: string | null
  type?: string
  groupId?: string
}

const whitespace = /\s+/g
const fullReleaseDate = /^\d{4}-\d{2}-\d{2}$/

function key(value: string) {
  return value.normalize('NFKC').trim().toLowerCase().replace(whitespace, ' ')
}

function names(values: string[]) {
  return [...new Set(values.map(key).filter(Boolean))].sort().join('\u001F')
}

function sameCredits(a: string[], b: string[]) {
  return Boolean(names(a) && names(a) === names(b))
}

function closeDuration(a?: number | null, b?: number | null) {
  return Boolean(a && b && Math.abs(a - b) <= 5000)
}

function sameTrack(title: string, artists: string[], length: number | null | undefined, candidate: MetadataCandidate) {
  return !candidate.disambiguation?.trim()
    && key(title) === key(candidate.title)
    && sameCredits(artists, candidate['artist-credit'].map(credit => credit.name))
    && closeDuration(length, candidate.length)
}

export function sameMetadataRecording(candidate: MetadataCandidate, track: CatalogTrack) {
  return ['original', 'unknown'].includes(track.version_kind)
    && sameTrack(track.title, track.artists.map(artist => artist.name), track.duration_ms, candidate)
}

function discoveryCredits(track: DiscoveryTrack) {
  return [track.artist.name, ...(track.contributors ?? []).map(artist => artist.name)]
}

function sameDiscoveryMetadata(track: DiscoveryTrack, candidate: MetadataCandidate) {
  const credits = discoveryCredits(track)
  if (sameTrack(track.title, credits, track.duration_ms, candidate)) return true
  // The server provides aliases only from recording/edition evidence. Each
  // alias has one artist label, so it cannot establish a full multi-artist credit.
  if (new Set(credits.map(key)).size !== 1 || candidate['artist-credit'].length !== 1) return false
  return (track.search_aliases ?? []).some(alias =>
    sameTrack(alias.title, [alias.artist], track.duration_ms, candidate))
}

export function unmatchedMetadataTracks(
  items: MetadataCandidate[], local: CatalogTrack[], discovery: DiscoveryTrack[],
) {
  return [...new Map(items.map(item => [item.id, item])).values()].filter(candidate =>
    candidate.releases.some(release => !release.status || release.status === 'Official')
    && !local.some(track => sameMetadataRecording(candidate, track))
    && !discovery.some(track => sameDiscoveryMetadata(track, candidate)),
  )
}

export function officialMetadataReleases(items: MetadataCandidate[]): MetadataRelease[] {
  return [...new Map(items.flatMap(item => item.releases
    .filter(release => !release.status || release.status === 'Official')
    .map(release => [release.id, {
      id: release.id,
      title: release.title,
      artistNames: (release['artist-credit'] ?? item['artist-credit']).map(credit => credit.name),
      date: release.date ?? release['release-group']?.['first-release-date'],
      editionDate: release.date,
      type: release['release-group']?.['primary-type']?.toLowerCase(),
      groupId: release['release-group']?.id,
    }] as const))).values()]
}

function sameRelease(a: { title: string; artists: string[]; date?: string | null; type?: string | null }, b: MetadataRelease) {
  return key(a.title) === key(b.title)
    && sameCredits(a.artists, b.artistNames)
    && Boolean(a.date && fullReleaseDate.test(a.date) && a.date === b.editionDate)
    && Boolean(a.type && b.type && a.type === b.type)
}

export function unmatchedMetadataReleases(items: MetadataCandidate[], local: LocalRelease[], discovery: DiscoveryAlbum[]) {
  return officialMetadataReleases(items).filter(release =>
    !local.some(album => sameRelease({
      title: album.title, artists: album.artists.map(artist => artist.name),
      date: album.release_date, type: album.type,
    }, release))
    && !discovery.some(album => sameRelease({
      title: album.title, artists: album.artist ? [album.artist.name] : [],
      date: album.release_date, type: album.release_type,
    }, release)),
  )
}

export function unmatchedDiscoveryArtists(items: DiscoveryArtist[], local: LocalArtist[]) {
  return items.filter(artist => !local.some(entry => entry.discovery_id === artist.id))
}

export function unmatchedDiscoveryAlbums(items: DiscoveryAlbum[], local: LocalRelease[]) {
  return items.filter(album => !local.some(entry => entry.discovery_id === album.id))
}

export function selectMetadataRelease(item: MetadataCandidate) {
  return officialMetadataReleases([item])
    .sort((a, b) => Number(key(b.title) === key(item.title)) - Number(key(a.title) === key(item.title))
      || (a.date ?? '9999').localeCompare(b.date ?? '9999'))[0]
}
