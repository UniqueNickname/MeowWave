import type { CatalogTrack, DiscoveryResult, DiscoveryTrack, ImportMetadataSource, ScanRow } from '../../../shared/platform'
import type { LogMatch } from './localAudioDiagnostics'
import type { AudioCandidate } from './localAudioMatching'
import { discoverCatalog, importMetadataPlan, readArtistProfile, readCatalogPage, readCatalogSearchPage, readDiscoveryAlbum } from '../../../shared/platform'
import { readDiscoveryTrackStates } from '../../../shared/platform/catalog'
import { logCandidates } from './localAudioDiagnostics'
import { albumTitleKey, audioNameKey, editionAudioSuggestion, sameCreditNames, soundtrackBase } from './localAudioMatching'
import { metadataChoiceSource } from './missingLookup'

export interface AudioAlbum {
  id: string
  title: string
  artist?: string
  year?: string
  priority?: number
  equivalence?: string
  preferredSavedIds?: string[]
  savedStateUnavailable?: boolean
}
interface AlbumLookup { tracks: AudioCandidate[]; incomplete: boolean; protectedSavedEdition?: boolean }
export type AlbumCache = Map<string, Promise<AlbumLookup>>
const MAX_ALBUMS = 12
const MAX_EDITIONS = 4
const MAX_PAGES = 5
const MAX_TRACKS = 250
const MAX_CREDIT_PROFILES = 64
const MAX_SAVED_EDITION_CHECKS = 24
const control = /\p{Cc}/gu
const urlPrefix = /^(?:[a-z][a-z0-9+.-]*:\/\/|www\.)/iu

const deezerReleaseId = /^[1-9]\d*$/

function releaseProvider(id: string): ImportMetadataSource | undefined {
  if (deezerReleaseId.test(id)) return 'deezer'
  switch (id.slice(0, 5)) {
    case 'mc-a-': return 'monochrome'
    case 'ne-a-': return 'netease'
    case 'bc-a-': return 'bandcamp'
    case 'kh-a-': return 'khinsider'
  }
}

async function discoveryPlan(): Promise<ImportMetadataSource[]> {
  try {
    // MusicBrainz can supply track candidates, not these discovery release IDs.
    return (await importMetadataPlan() ?? []).filter(provider => provider !== 'musicbrainz')
  } catch {
    return []
  }
}

function fromCatalog(record: CatalogTrack, album: AudioAlbum): AudioCandidate {
  return {
    id: record.id, kind: 'canonical', title: record.title, artists: record.artists.map(artist => artist.name),
    credit_aliases: record.artists.map(artist => ({ name: artist.name, aliases: artist.alias_names ?? [] })),
    album: album.title, duration: record.duration_ms, version: record.version_kind, evidence: 'catalog', edition: album,
  }
}

function fromDiscovery(track: DiscoveryTrack, album: AudioAlbum): AudioCandidate[] {
  const provider = metadataChoiceSource({ kind: 'discovery', id: track.id, title: track.title, artists: [] })
  if (!provider || (track.album?.id && track.album.id !== album.id)) return []
  return [{
    id: track.id, kind: 'discovery', title: track.title,
    artists: [...new Set([track.artist.name, ...(track.contributors ?? []).map(credit => credit.name)])],
    album: album.title, duration: track.duration_ms, evidence: 'provider', provider, edition: album, aliases: track.search_aliases,
  }]
}

async function catalogTracks(album: AudioAlbum, localOnly: boolean, signal: AbortSignal): Promise<AlbumLookup> {
  const tracks: AudioCandidate[] = []
  const seen = new Set<string | null>()
  let cursor: string | null = null
  do {
    if (signal.aborted) return { tracks: [], incomplete: true }
    seen.add(cursor)
    const page: Awaited<ReturnType<typeof readCatalogPage>> | null = await readCatalogPage({ kind: 'release', id: album.id, title: album.title }, cursor, localOnly, signal).catch(() => null)
    if (!page) return { tracks: tracks.slice(0, MAX_TRACKS), incomplete: true }
    for (const entry of page.items) {
      if (entry.kind === 'recording') tracks.push(fromCatalog(entry.recording, album))
    }
    cursor = page.next_cursor ?? null
  } while (cursor && !seen.has(cursor) && seen.size < MAX_PAGES && tracks.length < MAX_TRACKS)
  return { tracks: tracks.slice(0, MAX_TRACKS), incomplete: !!cursor || tracks.length > MAX_TRACKS }
}

type CreditProfile = Awaited<ReturnType<typeof readArtistProfile>>
type CreditProfiles = Map<string, Promise<CreditProfile | null>>

// The release response maps provider artist IDs to verified canonical UUIDs.
// Fetch only those identities, never search by a similar name or infer a
// translation from another artist merely appearing on the same release.
async function creditAliases(track: DiscoveryTrack, canonical: Record<string, string>, profiles: CreditProfiles, signal: AbortSignal) {
  const artists = [track.artist, ...(track.contributors ?? [])]
  const byName = new Map<string, string>()
  for (const artist of artists) {
    const key = audioNameKey(artist.name)
    const identity = canonical[artist.id] ?? artist.id
    if (byName.has(key) && byName.get(key) !== identity) return []
    byName.set(key, identity)
  }
  return (await Promise.all(artists.map(async (artist) => {
    const id = canonical[artist.id]
    if (!id || signal.aborted) return null
    let pending = profiles.get(id)
    if (!pending) {
      if (profiles.size >= MAX_CREDIT_PROFILES) return null
      pending = readArtistProfile(id, false).catch(() => null)
      profiles.set(id, pending)
    }
    const profile = await pending
    if (signal.aborted || profile?.id !== id) return null
    return { name: artist.name, aliases: [profile.name, ...(profile.alias_names ?? [])] }
  }))).filter(value => value !== null)
}

async function discoveryTracks(album: AudioAlbum, signal: AbortSignal, profiles: CreditProfiles) {
  let offset: number | null = 0
  let incomplete = false
  let exactHeader = false
  const seen = new Set<number>()
  const byId = new Map<string, AudioCandidate>()
  while (offset !== null && !seen.has(offset) && seen.size < MAX_PAGES && byId.size < MAX_TRACKS && !signal.aborted) {
    seen.add(offset)
    const page: DiscoveryResult | null = await discoverCatalog({ scope: 'release', id: album.id, offset }, false, signal).catch(() => null)
    if (!page) { incomplete = true; break }
    const headers = page.albums ?? []
    if (headers.length && !headers.some(release => release.id === album.id)) { incomplete = true; break }
    exactHeader ||= headers.some(release => release.id === album.id)
    for (const track of page.tracks ?? []) {
      if (byId.size >= MAX_TRACKS) { incomplete = true; break }
      // An exact header can cover later pages without their own repeated
      // header; a contradictory per-track release ID is always rejected.
      if (exactHeader || track.album?.id === album.id) {
        const aliases = await creditAliases(track, page.canonical_artists ?? {}, profiles, signal)
        for (const candidate of fromDiscovery(track, album)) byId.set(candidate.id, { ...candidate, credit_aliases: aliases })
      }
    }
    incomplete ||= page.partial
    offset = page.next_offset ?? null
  }
  if (signal.aborted) return { tracks: [], incomplete: true }
  const candidates = [...byId.values()]
  const known = Object.assign({}, ...await Promise.all(Array.from({ length: Math.ceil(candidates.length / 40) }, (_, index) =>
    readDiscoveryTrackStates(candidates.slice(index * 40, index * 40 + 40).map(track => track.id)).catch(() => ({})),
  ))) as Awaited<ReturnType<typeof readDiscoveryTrackStates>>
  const tracks = candidates.flatMap((track): AudioCandidate[] => {
    const state = known[track.id]
    if (state?.kind === 'ambiguous') return []
    if (state?.kind !== 'known' || state.recording.metadata?.discovery_album_id !== album.id) return [track]
    // Use canonical identity and duration without losing the exact provider's
    // contributors or aliases when the saved catalog snapshot is incomplete.
    const canonical = fromCatalog(state.recording, album)
    const fullCredits = sameCreditNames(track.title, track.artists, canonical)
    return [{ ...canonical, artists: fullCredits ? canonical.artists : [...new Set([...canonical.artists, ...track.artists])], provider: track.provider, aliases: track.aliases }]
  })
  return { tracks, incomplete: incomplete || offset !== null }
}

type SavedEquivalentChoice = { state: 'none' } | { state: 'prefer'; candidate: AudioCandidate }
  | { state: 'blocked'; reason: 'SAVED_EQUIVALENT_TRACK_UNVERIFIED' | 'SAVED_EQUIVALENT_AMBIGUOUS' | 'SAVED_EQUIVALENT_STATE_UNAVAILABLE' }

/** Called after ordinary full recording checks, never on a title-only suggestion. */
export function savedEquivalentCandidate(candidates: AudioCandidate[]): SavedEquivalentChoice {
  if (candidates.some(candidate => candidate.edition?.savedStateUnavailable))
    return { state: 'blocked', reason: 'SAVED_EQUIVALENT_STATE_UNAVAILABLE' }
  const first = candidates.find(candidate => candidate.edition?.preferredSavedIds?.length)?.edition
  if (!first?.equivalence || !first.preferredSavedIds?.length) return { state: 'none' }
  if (first.preferredSavedIds.length !== 1 || candidates.some(candidate => candidate.edition?.equivalence !== first.equivalence))
    return { state: 'blocked', reason: 'SAVED_EQUIVALENT_AMBIGUOUS' }
  const preferred = new Map(candidates.filter(candidate => candidate.edition?.id === first.preferredSavedIds![0]).map(candidate => [candidate.id, candidate]))
  if (!preferred.size) return { state: 'blocked', reason: 'SAVED_EQUIVALENT_TRACK_UNVERIFIED' }
  if (preferred.size !== 1) return { state: 'blocked', reason: 'SAVED_EQUIVALENT_AMBIGUOUS' }
  return { state: 'prefer', candidate: preferred.values().next().value! }
}

async function loadAlbum(title: string, localOnly: boolean, signal: AbortSignal): Promise<AlbumLookup> {
  const key = albumTitleKey(title)
  const planRequest = localOnly ? Promise.resolve([]) : discoveryPlan()
  const catalog = await readCatalogSearchPage({ kind: 'search', filter: 'release', query: title }, null, localOnly, signal).catch(() => null)
  const canonical = (catalog?.items ?? []).flatMap((entry): AudioAlbum[] =>
    entry.kind === 'release' && albumTitleKey(entry.release.title) === key
      ? [{ id: entry.release.id, title: entry.release.title, artist: entry.release.artists.map(artist => artist.name).join(', '), year: entry.release.release_date?.slice(0, 4) }]
      : [],
  )
  const local = await Promise.all(canonical.slice(0, MAX_EDITIONS).map(album => catalogTracks(album, localOnly, signal)))
  const localTracks = local.flatMap(result => result.tracks)
  const localIncomplete = !catalog || local.some(result => result.incomplete)
  if (localOnly || signal.aborted) return { tracks: localTracks, incomplete: localIncomplete }

  const plan = await planRequest
  const bestSource = plan[0]
  const editions = new Map<string, AudioAlbum>()
  const savedState = new Map<string, Promise<boolean | null>>()
  let incomplete = localIncomplete
  const read = async (q: string, releaseOnly: boolean) => {
    if (signal.aborted) return
    const result = await discoverCatalog(releaseOnly ? { scope: 'release', q, offset: 0 } : { q }, false, signal).catch(() => null)
    incomplete ||= !result || result.partial
    for (const album of result?.albums ?? []) {
      if (albumTitleKey(album.title) !== key) continue
      const provider = releaseProvider(album.id)
      const rank = provider ? plan.indexOf(provider) : -1
      const card: AudioAlbum = editions.get(album.id) ?? { id: album.id, title: album.title, artist: album.artist?.name,
        year: album.release_date?.slice(0, 4), priority: rank < 0 ? undefined : rank }
      editions.set(album.id, card)
      // The server emits direct aliases only after release equivalence proof.
      // Never infer an equivalence merely because two album titles agree, or
      // join partial groups across different search responses.
      if (!provider || card.equivalence || signal.aborted) continue
      const members = [album.id, ...Object.entries(result?.release_card_aliases ?? {})
        .filter(([alias, target]) => target === album.id && alias !== album.id && !!releaseProvider(alias))
        .filter(([alias]) => !(result?.albums ?? []).some(visible => visible.id === alias))
        .map(([alias]) => alias)]
      if (members.length < 2 || members.some(id => editions.get(id)?.equivalence)) continue
      const missing = members.filter(id => !savedState.has(id))
      if (savedState.size + missing.length > MAX_SAVED_EDITION_CHECKS) { card.savedStateUnavailable = true; continue }
      for (const id of missing) {
        savedState.set(id, readDiscoveryAlbum(id).then(state => state.pending || state.conflict ? null : state.active).catch(() => null))
      }
      const states = await Promise.all(members.map(async id => ({ id, active: await savedState.get(id) })))
      if (signal.aborted) continue
      const saved = states.filter(state => state.active === true).map(state => state.id)
      const unavailable = states.some(state => state.active === null || state.active === undefined)
      if (!saved.length && !unavailable) continue
      const equivalence = JSON.stringify([...members].sort())
      card.equivalence = equivalence
      card.preferredSavedIds = saved
      if (unavailable) card.savedStateUnavailable = true
      for (const id of saved) {
        if (id === album.id) continue
        const source = releaseProvider(id)!
        const priority = plan.indexOf(source)
        // A disabled provider stays disabled. Keep its saved ID on the group
        // so an unavailable saved edition cannot trigger a duplicate import.
        if (priority < 0) continue
        editions.set(id, { ...card, id, priority })
      }
    }
  }
  await read(title, true)
  if (!editions.size) await read(title, false)
  // A less-preferred edition must not prevent a normalized soundtrack lookup.
  // Search by the shorter title, but still compare edition titles and tracklists.
  const base = soundtrackBase(title)
  if (base && base !== title && (!editions.size || (bestSource && ![...editions.values()].some(album => album.priority === 0))))
    await read(base, false)
  const selected = [...editions.values()].sort((a, b) => Number(!!b.preferredSavedIds?.includes(b.id)) - Number(!!a.preferredSavedIds?.includes(a.id))
    || (a.priority ?? Infinity) - (b.priority ?? Infinity)).slice(0, MAX_EDITIONS)
  const profiles: CreditProfiles = new Map()
  const remote = await Promise.all(selected.map(album => discoveryTracks(album, signal, profiles)))
  return { tracks: [...localTracks, ...remote.flatMap(result => result.tracks)], incomplete: incomplete || remote.some(result => result.incomplete),
    protectedSavedEdition: [...editions.values()].some(edition => edition.preferredSavedIds?.length || edition.savedStateUnavailable) }
}

export async function albumAudioCandidates(row: ScanRow, cache: AlbumCache, offline: boolean, signal: AbortSignal, onIncomplete?: () => void, log?: LogMatch, onProtectedSavedEdition?: () => void) {
  const album = row.tags?.album?.replaceAll(control, ' ').trim()
  if (!album || urlPrefix.test(album) || Array.from(album).length > 200) { log?.('album', 'ALBUM_TAG_UNUSABLE'); return [] }
  const key = albumTitleKey(album)
  if (!key) { log?.('album', 'ALBUM_KEY_EMPTY'); return [] }
  let lookup = cache.get(key)
  if (!lookup) {
    if (cache.size >= MAX_ALBUMS) { log?.('album', 'ALBUM_CACHE_LIMIT'); return [] }
    lookup = loadAlbum(album, offline, signal)
    cache.set(key, lookup)
  }
  const { tracks, incomplete, protectedSavedEdition } = await lookup
  if (signal.aborted) return []
  if (incomplete) { onIncomplete?.(); log?.('album', 'PARTIAL_TRACKLIST') }
  if (protectedSavedEdition) onProtectedSavedEdition?.()
  logCandidates(log, row, 'album', tracks)
  const seen = new Set<string>()
  const candidates = tracks.filter((candidate) => {
    const id = `${candidate.edition?.id}:${candidate.kind}:${candidate.id}`
    if (seen.has(id) || !editionAudioSuggestion(row, candidate)) return false
    seen.add(id)
    return true
  })
  log?.('album', 'EDITION_SUGGESTIONS', candidates.length, candidates[0])
  return candidates
}
