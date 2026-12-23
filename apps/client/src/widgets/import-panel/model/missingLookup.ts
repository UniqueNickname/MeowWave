import type { DiscoveryTrack, ImportItemInput, ImportMetadataSource  } from '../../../shared/platform'
import { importMetadataPlan, queryImportMetadata } from '../../../shared/platform'
import { waitForForegroundPlayback } from '../../../shared/platform/playbackPriority'
import { diagnosticCode } from './importDiagnostics'
import { playlistTitleMatches, spotifyPrimaryCredit } from './importTitleIdentity'
import { artistKey } from './yandexTiming'

export interface MissingChoice {
  kind: 'release' | 'discovery'
  id: string
  title: string
  artists: string[]
  album?: string | null
  length?: number | null
  provider?: ImportMetadataSource
  versionHint?: string
  releaseType?: string | null
  artwork?: string | null
}

export type ProviderCooldowns = Map<ImportMetadataSource, number>

const whitespace = /\s+/g
const deezerId = /^[1-9]\d*$/
const partialVersionWords = /\b(?:live|remix|cover|karaoke|acoustic|instrumental|demo|edit|remaster(?:ed)?|extended|nightcore|slowed|sped)\b/giu

function normalize(value: string) {
  return value.normalize('NFKC').trim().toLowerCase().replace(whitespace, ' ')
}

function uniqueNames(values: string[]) {
  return [...new Set(values.map(normalize))].sort().join('\u001F')
}

export function sameRecording(item: ImportItemInput, title: string, artists: string[], length?: number | null) {
  return Boolean(item.title && item.artists?.length && artists.length)
    && normalize(item.title!) === normalize(title)
    && uniqueNames(item.artists ?? []) === uniqueNames(artists)
    && (!item.duration_ms || (!!length && Math.abs(item.duration_ms - length) <= 5000))
}

/** Playlist-only fallback for credits whose artist lookup completed without a page. */
export function compatiblePlaylistRecording(item: ImportItemInput, title: string, artists: string[], length?: number | null, album?: string | null, sourceAlbum?: string, unindexed?: ReadonlySet<string>) {
  if (sameRecording(item, title, artists, length)) return true
  if (!item.title || !artists.length) return false
  const spotify = unindexed !== undefined && spotifyPrimaryCredit(item)
  if (!spotify && (!unindexed?.size || normalize(title) !== normalize(item.title))) return false
  if (spotify && !playlistTitleMatches(item.title, title)) return false
  if (item.duration_ms && (!length || Math.abs(item.duration_ms - length) > 5000)) return false
  if (!item.duration_ms && (!sourceAlbum || !album || !(spotify ? playlistTitleMatches(sourceAlbum, album) : normalize(sourceAlbum) === normalize(album)))) return false
  const signature = (value: string) => [...new Set(Array.from(value.matchAll(partialVersionWords), match => match[0]!.toLowerCase()))].sort().join('|')
  if (signature(`${item.title} ${sourceAlbum ?? ''}`) !== signature(`${title} ${album ?? ''}`)) return false
  const requested = item.artists ?? []
  const returned = new Set(artists.map(normalize))
  const names = new Set(requested.map(normalize))
  if (spotify && returned.has(normalize(requested[0]!))) return true
  if (!unindexed?.size) return false
  return artists.every(artist => names.has(normalize(artist)))
    && requested.some(artist => !unindexed.has(artistKey(artist)) && returned.has(normalize(artist)))
    && requested.every(artist => returned.has(normalize(artist)) || unindexed.has(artistKey(artist)))
}

export interface MissingChoiceGroup {
  choice: MissingChoice
  count: number
  matchesAlbum: boolean
}

export function groupMissingChoices(choices: MissingChoice[], album?: string): MissingChoiceGroup[] {
  const groups = new Map<string, MissingChoiceGroup>()
  for (const choice of choices) {
    // Metadata candidates with identical visible fields are one choice in
    // the UI only. Keep the underlying provider IDs in the job checkpoint.
    const key = choice.album && choice.length
      ? JSON.stringify([normalize(choice.title), uniqueNames(choice.artists), normalize(choice.album), Math.floor(choice.length / 1000), normalize(choice.versionHint ?? '')])
      : JSON.stringify([choice.kind, choice.id])
    const existing = groups.get(key)
    if (existing) {
      groups.set(key, {
        ...existing,
        count: existing.count + 1,
      })
    } else {
      groups.set(key, { choice, count: 1, matchesAlbum: !!album && normalize(choice.album ?? '') === normalize(album) })
    }
  }
  return [...groups.values()]
}


// Prior checkpoints did not carry a separate source field. Only recognize
// metadata identities validated by the central catalog; drop old audio rows.
export function metadataChoiceSource(choice: MissingChoice): ImportMetadataSource | undefined {
  if (choice.kind === 'release') return 'musicbrainz'
  if (choice.kind !== 'discovery') return undefined
  if (deezerId.test(choice.id)) return 'deezer'
  if (choice.id.startsWith('bc-t-')) return 'bandcamp'
  if (choice.id.startsWith('ne-t-')) return 'netease'
  if (choice.id.startsWith('mc-t-')) return 'monochrome'
  if (choice.id.startsWith('kh-t-')) return 'khinsider'
  return undefined
}

export function allowedChoices(choices: MissingChoice[], plan: ImportMetadataSource[]) {
  const priority = (choice: MissingChoice) => plan.findIndex(source => metadataChoiceSource(choice) === source)
  return choices.filter(choice => priority(choice) >= 0)
    .sort((left, right) => priority(left) - priority(right))
}

function discoveryArtists(track: DiscoveryTrack) {
  return [...new Set([track.artist.name, ...(track.contributors ?? []).map(artist => artist.name)])]
}

function retrySeconds(error: unknown) {
  if (typeof error === 'object' && error && 'retry_after_seconds' in error
    && typeof error.retry_after_seconds === 'number' && Number.isFinite(error.retry_after_seconds)) {
    return Math.max(1, error.retry_after_seconds)
  }
  return error === 'RATE_LIMIT_EXCEEDED' ? 60 : 0
}

export async function lookupMissingTrack(
  item: ImportItemInput, album: string | undefined, cooldowns: ProviderCooldowns, current: () => boolean, exhaustive = false,
  diagnostic?: (code: string, provider?: ImportMetadataSource, count?: number) => void,
  unindexed?: ReadonlySet<string>,
) {
  const choices: MissingChoice[] = []
  const answered = new Set<ImportMetadataSource>()
  let partial = false
  const title = item.title
  const artist = item.artists?.[0]
  if (!title || !artist || !current()) return { choices, partial, answered: false }
  try {
    if (!await waitForForegroundPlayback(current)) return { choices, partial, answered: false }
    const plan = await importMetadataPlan()
    const known = unindexed ? [...new Set(item.artists ?? [])].filter(name => !unindexed.has(artistKey(name))) : []
    const queryArtists = known.length ? known : [artist]
    if (!plan.length) diagnostic?.('NO_ENABLED_PROVIDERS')
    let stop = false
    for (const provider of plan) {
      if (!current()) break
      if ((cooldowns.get(provider) ?? 0) > Date.now()) {
        partial = true
        diagnostic?.('PROVIDER_COOLDOWN', provider)
        continue
      }
      for (const searchArtist of queryArtists) {
        try {
          if (!await waitForForegroundPlayback(current)) { stop = true; break }
          const result = await queryImportMetadata(provider, title, searchArtist)
          if (!current()) break
          if (result.disabled) { diagnostic?.('PROVIDER_DISABLED', provider); break }
          partial ||= !!result.partial
          const matches: MissingChoice[] = []
          for (const track of result.tracks ?? []) {
            const artists = discoveryArtists(track)
            if (compatiblePlaylistRecording(item, track.title, artists, track.duration_ms, track.album?.title, album, unindexed))
              matches.push({ kind: 'discovery', provider, id: track.id, title: track.title, artists, album: track.album?.title, releaseType: track.album?.release_type, length: track.duration_ms, artwork: track.album?.artwork })
          }
          for (const track of result.recordings ?? []) {
            const artists = track['artist-credit'].map(credit => credit.name)
            const canonical = track['artist-credit'].map(credit => credit.artist?.name ?? credit.name)
            for (const release of track.releases.filter(release => !release.status || release.status === 'Official')) {
              if (!compatiblePlaylistRecording(item, track.title, artists, track.length, release.title, album, unindexed)
                && !compatiblePlaylistRecording(item, track.title, canonical, track.length, release.title, album, unindexed)) continue
              matches.push({ kind: 'release', provider, id: release.id, title: track.title, artists, album: release.title, releaseType: release['release-group']?.['primary-type']?.toLowerCase(), length: track.length, versionHint: track.disambiguation || undefined })
            }
          }
          if (album) matches.sort((a, b) => Number(normalize(b.album ?? '') === normalize(album)) - Number(normalize(a.album ?? '') === normalize(album)))
          for (const choice of matches) {
            if (metadataChoiceSource(choice) === provider && !choices.some(previous => previous.kind === choice.kind && previous.id === choice.id))
              choices.push(choice)
          }
          const returned = (result.tracks?.length ?? 0) + (result.recordings?.length ?? 0)
          diagnostic?.(result.partial ? 'PROVIDER_PARTIAL' : matches.length ? 'PROVIDER_MATCHES' : returned ? 'PROVIDER_METADATA_MISMATCH' : 'PROVIDER_NO_MATCH', provider, matches.length || returned)
          if (!result.partial) answered.add(provider)
          // Once the highest-priority usable provider supplies one unambiguous
          // eligible edition, further upstream calls cannot improve its rank.
          const groups = groupMissingChoices(choices, album).filter(group => !album || group.matchesAlbum)
          if (!exhaustive && !partial && groups.length === 1 && groups[0]?.choice.length && !groups[0].choice.versionHint) { stop = true; break }
          if (!result.partial && matches.some(choice => sameRecording(item, choice.title, choice.artists, choice.length))) break
        } catch (error) {
          diagnostic?.(diagnosticCode(error), provider)
          partial = true
          const seconds = retrySeconds(error)
          if (seconds) { cooldowns.set(provider, Date.now() + seconds * 1000); break }
        }
      }
      if (stop) break
    }
    // A provider could have been disabled or reprioritized while another
    // provider was answering. Before exposing candidates fetch fresh rules.
    const latest = choices.length && current() ? await importMetadataPlan() : plan
    const allowed = allowedChoices(choices, latest)
    if (unindexed?.size) allowed.sort((a, b) => Number(sameRecording(item, b.title, b.artists, b.length)) - Number(sameRecording(item, a.title, a.artists, a.length)))
    return {
      choices: allowed.slice(0, 12),
      partial: latest.length > 0 && partial,
      answered: latest.some(provider => answered.has(provider)),
      disabled: !latest.length,
    }
  } catch (reason) {
    diagnostic?.(diagnosticCode(reason))
    return { choices: [], partial: true, answered: false }
  }
}
