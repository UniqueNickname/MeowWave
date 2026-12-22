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

interface ReleaseSummary {
  title: string
  artists: string[]
  date?: string | null
  type?: string | null
}

const whitespace = /\s+/g
const fullReleaseDate = /^\d{4}-\d{2}-\d{2}$/
const titleSeparators = /[^\p{L}\p{N}]+/gu

function key(value: string) {
  return value.normalize('NFKC').trim().toLowerCase().replace(whitespace, ' ')
}

function displayTitleKey(title: string) {
  return key(title).replace(titleSeparators, ' ').trim()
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

function sameReleaseLabel(a: ReleaseSummary, b: MetadataRelease, titleKey = key) {
  return titleKey(a.title) === titleKey(b.title)
    && sameCredits(a.artists, b.artistNames)
    && Boolean(a.type && b.type && a.type === b.type)
}

function fromDiscovery(album: DiscoveryAlbum): ReleaseSummary {
  return { title: album.title, artists: album.artist ? [album.artist.name] : [], date: album.release_date, type: album.release_type }
}

export function discographyEvidenceAlbums(items: MetadataCandidate[], discovery: DiscoveryAlbum[]) {
  const editions = officialMetadataReleases(items)
  return discovery.filter((album) => {
    const sameLabel = editions.filter(edition => sameReleaseLabel(fromDiscovery(album), edition, displayTitleKey))
    return sameLabel.some(edition => edition.editionDate)
      && !sameLabel.some(edition => edition.editionDate === album.release_date)
  })
}

function matchesReleaseTracks(album: DiscoveryAlbum, tracks: DiscoveryTrack[], candidates: MetadataCandidate[], releaseIds: Set<string>) {
  if (!tracks.length || (tracks.length === 1 && album.release_type !== 'single')) return false
  const names = new Set(tracks.map(track => displayTitleKey(track.title)))
  if (names.size !== tracks.length) return false
  const linked = candidates.filter(item => !item.disambiguation?.trim() && item.releases.some(release => releaseIds.has(release.id)))
  return tracks.every(track => linked.some(item =>
    displayTitleKey(item.title) === displayTitleKey(track.title)
    && closeDuration(item.length, track.duration_ms)
    && (sameCredits(discoveryCredits(track), item['artist-credit'].map(credit => credit.name))
      || (item['artist-credit'].length === 1 && key(item['artist-credit'][0]!.name) === key(track.artist.name))),
  ))
}

export function unmatchedMetadataReleases(
  items: MetadataCandidate[], local: LocalRelease[], discovery: DiscoveryAlbum[],
  discography = false, releaseTracks?: Readonly<Record<string, DiscoveryTrack[]>>,
) {
  const knownLocal = local.map(album => ({
    title: album.title, artists: album.artists.map(artist => artist.name),
    date: album.release_date, type: album.type,
  }))
  const known = [...knownLocal, ...discovery.map(fromDiscovery)]
  const editions = officialMetadataReleases(items)
  const matchesDatedEdition = (release: MetadataRelease, titleKey = key) => known.some(album =>
    album.date && fullReleaseDate.test(album.date) && album.date === release.editionDate
    && sameReleaseLabel(album, release, titleKey))
  if (!discography) return editions.filter(release => !matchesDatedEdition(release))

  const groups = new Map<string, MetadataRelease[]>()
  for (const edition of editions) {
    const id = edition.groupId ?? edition.id
    const group = groups.get(id) ?? []
    group.push(edition)
    groups.set(id, group)
  }
  // MusicBrainz can list a transliteration as a pseudo-release in the same group.
  const aliases = items.flatMap(item => item.releases
    .filter(release => release.status === 'Pseudo-Release' && release['release-group']?.id)
    .map(release => ({
      id: release.id,
      title: release.title,
      artistNames: (release['artist-credit'] ?? item['artist-credit']).map(credit => credit.name),
      editionDate: release.date,
      groupId: release['release-group']?.id,
      type: release['release-group']?.['primary-type']?.toLowerCase(),
    })))
  const representedGroups = new Set(aliases.filter(alias => matchesDatedEdition(alias, displayTitleKey)).map(alias => alias.groupId))
  const distinctKnown = [...knownLocal, ...unmatchedDiscoveryAlbums(discovery, local).map(fromDiscovery)]
  return [...groups.values()].flatMap((group) => {
    const first = group[0]!
    if (representedGroups.has(first.groupId) || group.some(edition => matchesDatedEdition(edition, displayTitleKey))) return []
    const dated = group.filter(edition => edition.editionDate && fullReleaseDate.test(edition.editionDate))
    if (!dated.length && first.type === 'single' && distinctKnown.filter(album => sameReleaseLabel(album, first)).length === 1) return []
    const releaseIds = new Set(group.map(edition => edition.id))
    if (releaseTracks && discovery.some(album => sameReleaseLabel(fromDiscovery(album), first, displayTitleKey)
      && releaseTracks[album.id] && matchesReleaseTracks(album, releaseTracks[album.id]!, items, releaseIds))) return []
    return [dated[0] ?? first]
  })
}

function localArtistRoot(artist: LocalArtist, canonical: Readonly<Record<string, string>>) {
  return canonical[artist.discovery_id ?? ''] ?? canonical[artist.id] ?? artist.id
}

export function canonicalLocalArtists(entries: Extract<CatalogEntry, { kind: 'artist' }>[], canonical: Readonly<Record<string, string>> = {}) {
  const unique = new Map<string, typeof entries[number]>()
  for (const entry of entries) {
    const id = localArtistRoot(entry.artist, canonical)
    if (!unique.has(id) || entry.artist.id === id)
      unique.set(id, entry.artist.id === id ? entry : { ...entry, artist: { ...entry.artist, id } })
  }
  return [...unique.values()]
}

export function unmatchedDiscoveryArtists(items: DiscoveryArtist[], local: LocalArtist[], canonical: Record<string, string> = {}) {
  const seen = new Set(local.flatMap(entry => [entry.id, entry.discovery_id, localArtistRoot(entry, canonical)].filter((id): id is string => typeof id === 'string')))
  return items.filter((artist) => {
    const id = canonical[artist.id] ?? artist.id
    if (seen.has(id) || seen.has(artist.id)) return false
    seen.add(id)
    return true
  })
}

export function releaseCardKey(id: string, aliases: Readonly<Record<string, string>> = {}) {
  return Object.hasOwn(aliases, id) ? aliases[id]! : id
}

export function uniqueLocalReleaseCards(
  entries: Extract<CatalogEntry, { kind: 'release' }>[],
  aliases: Readonly<Record<string, string>> = {},
  preferredOnline: readonly DiscoveryAlbum[] = [],
) {
  const preferred = new Map(preferredOnline.map(album => [album.id, album.title]))
  const representatives = new Set(Object.values(aliases))
  const seen = new Set<string>()
  return entries.filter(({ release }) => {
    const raw = release.discovery_id ?? release.id
    const id = releaseCardKey(raw, aliases)
    // In search and on artist pages use the server's chosen metadata route, even when
    // the lower-priority alias is already saved locally. No saved file or
    // catalog row is changed. When offline, retain the available local card.
    if (raw !== id && preferred.has(id)) return false
    if (seen.has(id)) return false
    seen.add(id)
    return true
  }).map((entry) => {
    const raw = entry.release.discovery_id ?? entry.release.id
    const title = representatives.has(raw) ? preferred.get(raw) : undefined
    return title && title !== entry.release.title
      ? { ...entry, release: { ...entry.release, title } }
      : entry
  })
}

export function unmatchedDiscoveryAlbums(items: DiscoveryAlbum[], local: LocalRelease[], aliases: Readonly<Record<string, string>> = {}) {
  const known = new Set(local.flatMap(entry => entry.discovery_id ? [releaseCardKey(entry.discovery_id, aliases)] : []))
  return items.filter(album => !known.has(releaseCardKey(album.id, aliases)))
}

export function selectMetadataRelease(item: MetadataCandidate) {
  return officialMetadataReleases([item])
    .sort((a, b) => Number(key(b.title) === key(item.title)) - Number(key(a.title) === key(item.title))
      || (a.date ?? '9999').localeCompare(b.date ?? '9999'))[0]
}
