import type { DiscoveryTrack, ImportItemInput, ImportMetadataSource  } from '../../../shared/platform'
import { importMetadataPlan, queryImportMetadata } from '../../../shared/platform'
import { waitForForegroundPlayback } from '../../../shared/platform/playbackPriority'
import { diagnosticCode } from './importDiagnostics'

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
    if (!plan.length) diagnostic?.('NO_ENABLED_PROVIDERS')
    for (const provider of plan) {
      if (!current()) break
      if ((cooldowns.get(provider) ?? 0) > Date.now()) {
        partial = true
        diagnostic?.('PROVIDER_COOLDOWN', provider)
        continue
      }
      try {
        if (!await waitForForegroundPlayback(current)) break
        const result = await queryImportMetadata(provider, title, artist)
        if (!current()) break
        if (result.disabled) { diagnostic?.('PROVIDER_DISABLED', provider); continue }
        partial ||= !!result.partial
        const matches: MissingChoice[] = []
        for (const track of result.tracks ?? []) {
          const artists = discoveryArtists(track)
          if (sameRecording(item, track.title, artists, track.duration_ms))
            matches.push({ kind: 'discovery', provider, id: track.id, title: track.title, artists, album: track.album?.title, releaseType: track.album?.release_type, length: track.duration_ms, artwork: track.album?.artwork })
        }
        for (const track of result.recordings ?? []) {
          const artists = track['artist-credit'].map(credit => credit.name)
          const canonical = track['artist-credit'].map(credit => credit.artist?.name ?? credit.name)
          if (!sameRecording(item, track.title, artists, track.length) && !sameRecording(item, track.title, canonical, track.length)) continue
          for (const release of track.releases.filter(release => !release.status || release.status === 'Official'))
            matches.push({ kind: 'release', provider, id: release.id, title: track.title, artists, album: release.title, releaseType: release['release-group']?.['primary-type']?.toLowerCase(), length: track.length, versionHint: track.disambiguation || undefined })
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
        if (!exhaustive && !partial && groups.length === 1 && groups[0]?.choice.length && !groups[0].choice.versionHint) break
      } catch (error) {
        diagnostic?.(diagnosticCode(error), provider)
        partial = true
        const seconds = retrySeconds(error)
        if (seconds) cooldowns.set(provider, Date.now() + seconds * 1000)
      }
    }
    // A provider could have been disabled or reprioritized while another
    // provider was answering. Before exposing candidates fetch fresh rules.
    const latest = choices.length && current() ? await importMetadataPlan() : plan
    return {
      choices: allowedChoices(choices, latest).slice(0, 12),
      partial: latest.length > 0 && partial,
      answered: latest.some(provider => answered.has(provider)),
      disabled: !latest.length,
    }
  } catch (reason) {
    diagnostic?.(diagnosticCode(reason))
    return { choices: [], partial: true, answered: false }
  }
}
