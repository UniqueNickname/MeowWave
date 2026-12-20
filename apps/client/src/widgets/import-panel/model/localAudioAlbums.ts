import type { CatalogTrack, DiscoveryTrack, ScanRow } from '../../../shared/platform'
import type { AudioCandidate } from './localAudioMatching'
import { discoverCatalog, readCatalogPage, readCatalogSearchPage } from '../../../shared/platform'
import { readDiscoveryTrackStates } from '../../../shared/platform/catalog'
import { audioNameKey, sameReleaseAudioSuggestion } from './localAudioMatching'
import { metadataChoiceSource } from './missingLookup'

export interface AudioAlbum {
  id: string
  title: string
  artist?: string
  year?: string
}
export type AlbumCache = Map<string, Promise<AudioCandidate[]>>
const MAX_ALBUMS = 12
const MAX_EDITIONS = 4
const MAX_PAGES = 5
const MAX_TRACKS = 250
const control = /\p{Cc}/gu
const urlPrefix = /^(?:[a-z][a-z0-9+.-]*:\/\/|www\.)/iu

function fromCatalog(record: CatalogTrack, album: AudioAlbum): AudioCandidate {
  return {
    id: record.id, kind: 'canonical', title: record.title, artists: record.artists.map(artist => artist.name),
    album: album.title, duration: record.duration_ms, version: record.version_kind, evidence: 'catalog', edition: album,
  }
}

function fromDiscovery(track: DiscoveryTrack, album: AudioAlbum): AudioCandidate[] {
  const provider = metadataChoiceSource({ kind: 'discovery', id: track.id, title: track.title, artists: [] })
  if (!provider || (track.album?.id && track.album.id !== album.id)) return []
  return [{
    id: track.id, kind: 'discovery', title: track.title,
    artists: [...new Set([track.artist.name, ...(track.contributors ?? []).map(credit => credit.name)])],
    album: album.title, duration: track.duration_ms, evidence: 'provider', provider, edition: album,
  }]
}

async function catalogTracks(album: AudioAlbum, localOnly: boolean, signal: AbortSignal) {
  const tracks: AudioCandidate[] = []
  const seen = new Set<string | null>()
  let cursor: string | null = null
  do {
    if (signal.aborted) return []
    seen.add(cursor)
    const page = await readCatalogPage({ kind: 'release', id: album.id, title: album.title }, cursor, localOnly, signal)
    for (const entry of page.items) {
      if (entry.kind === 'recording') tracks.push(fromCatalog(entry.recording, album))
    }
    cursor = page.next_cursor ?? null
  } while (cursor && !seen.has(cursor) && seen.size < MAX_PAGES && tracks.length < MAX_TRACKS)
  return tracks.slice(0, MAX_TRACKS)
}

async function discoveryTracks(album: AudioAlbum, signal: AbortSignal) {
  const page = await discoverCatalog({ scope: 'release', id: album.id, offset: 0 }, false, signal)
  // Do not use a tracklist accidentally returned for another ID/edition.
  const exactHeader = page.albums?.some(release => release.id === album.id)
  const candidates = (page.tracks ?? []).slice(0, MAX_TRACKS).flatMap(track =>
    exactHeader || track.album?.id === album.id ? fromDiscovery(track, album) : [],
  )
  const known = Object.assign({}, ...await Promise.all(Array.from({ length: Math.ceil(candidates.length / 40) }, (_, index) =>
    readDiscoveryTrackStates(candidates.slice(index * 40, index * 40 + 40).map(track => track.id)).catch(() => ({})),
  ))) as Awaited<ReturnType<typeof readDiscoveryTrackStates>>
  return candidates.flatMap((track): AudioCandidate[] => {
    const state = known[track.id]
    if (state?.kind === 'ambiguous') return []
    return [state?.kind === 'known' && state.recording.metadata?.discovery_album_id === album.id
      ? fromCatalog(state.recording, album) : track]
  })
}

async function loadAlbum(title: string, localOnly: boolean, signal: AbortSignal) {
  const key = audioNameKey(title)
  const catalog = await readCatalogSearchPage({ kind: 'search', filter: 'release', query: title }, null, localOnly, signal).catch(() => null)
  const canonical = (catalog?.items ?? []).flatMap((entry): AudioAlbum[] =>
    entry.kind === 'release' && audioNameKey(entry.release.title) === key
      ? [{ id: entry.release.id, title: entry.release.title, artist: entry.release.artists.map(artist => artist.name).join(', '), year: entry.release.release_date?.slice(0, 4) }]
      : [],
  )
  const local = await Promise.all(canonical.slice(0, MAX_EDITIONS).map(album => catalogTracks(album, localOnly, signal).catch(() => [])))
  if (localOnly || signal.aborted) return local.flat()
  const external = await discoverCatalog({ scope: 'release', q: title, offset: 0 }, false, signal).catch(() => null)
  const editions = (external?.albums ?? []).filter(album => audioNameKey(album.title) === key)
    .slice(0, MAX_EDITIONS).map(album => ({
      id: album.id, title: album.title, artist: album.artist?.name, year: album.release_date?.slice(0, 4),
    }))
  const remote = await Promise.all(editions.map(album => discoveryTracks(album, signal).catch(() => [])))
  return [...local.flat(), ...remote.flat()]
}

export async function albumAudioCandidates(row: ScanRow, cache: AlbumCache, offline: boolean, signal: AbortSignal) {
  const album = row.tags?.album?.replaceAll(control, ' ').trim()
  if (!album || urlPrefix.test(album) || Array.from(album).length > 200) return []
  const key = audioNameKey(album)
  let tracks = cache.get(key)
  if (!tracks) {
    if (cache.size >= MAX_ALBUMS) return []
    tracks = loadAlbum(album, offline, signal)
    cache.set(key, tracks)
  }
  if (signal.aborted) return []
  const seen = new Set<string>()
  return (await tracks).filter((candidate) => {
    const id = `${candidate.edition?.id}:${candidate.kind}:${candidate.id}`
    if (seen.has(id) || !sameReleaseAudioSuggestion(row, candidate)) return false
    seen.add(id)
    return true
  })
}
