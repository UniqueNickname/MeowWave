import type { DiscoveryTrack, ExternalTrack, ImportItemInput, MusicSearchProvider } from '../../../shared/platform'
import { discoverCatalog, searchMetadata, searchMusic } from '../../../shared/platform'
import { waitForForegroundPlayback } from '../../../shared/platform/playbackPriority'

export interface MissingChoice {
  kind: 'release' | 'discovery' | 'audio'
  id: string
  title: string
  artists: string[]
  album?: string | null
  length?: number | null
  source?: ExternalTrack
  versionHint?: string
  artwork?: string | null
}

type Provider = 'musicbrainz' | 'deezer' | MusicSearchProvider
export type BlockedProviders = Set<Provider>

const whitespace = /\s+/g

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

export function groupMissingChoices(choices: MissingChoice[], album?: string, preferDiscovery = true): MissingChoiceGroup[] {
  const groups = new Map<string, MissingChoiceGroup>()
  for (const choice of choices) {
    // Metadata candidates with identical visible fields are one choice in
    // the UI only. Keep the underlying provider IDs in the job checkpoint.
    const key = choice.kind !== 'audio' && choice.album && choice.length
      ? JSON.stringify([normalize(choice.title), uniqueNames(choice.artists), normalize(choice.album), Math.floor(choice.length / 1000), normalize(choice.versionHint ?? '')])
      : JSON.stringify([choice.kind, choice.id])
    const existing = groups.get(key)
    if (existing) {
      groups.set(key, {
        ...existing,
        count: existing.count + 1,
        choice: preferDiscovery && existing.choice.kind === 'release' && choice.kind === 'discovery' ? choice : existing.choice,
      })
    } else {
      groups.set(key, { choice, count: 1, matchesAlbum: !!album && normalize(choice.album ?? '') === normalize(album) })
    }
  }
  return [...groups.values()].sort((a, b) => Number(b.matchesAlbum) - Number(a.matchesAlbum))
}

function hasSufficientChoice(choices: MissingChoice[], album?: string) {
  const groups = groupMissingChoices(choices, album)
  const relevant = album ? groups.filter(group => group.matchesAlbum) : groups
  return relevant.length === 1 && !!relevant[0]?.choice.length && !relevant[0]?.choice.versionHint
}

function equivalentEdition(left: MissingChoice, right: MissingChoice) {
  return left.kind !== right.kind && left.kind !== 'audio' && right.kind !== 'audio'
    && !left.versionHint && !right.versionHint && !!left.album && !!right.album
    && normalize(left.album) === normalize(right.album)
    && !!left.length && !!right.length && Math.abs(left.length - right.length) <= 5000
    && normalize(left.title) === normalize(right.title) && uniqueNames(left.artists) === uniqueNames(right.artists)
}

function discoveryArtists(track: DiscoveryTrack) {
  return [...new Set([track.artist.name, ...(track.contributors ?? []).map(artist => artist.name)])]
}

interface LookupOptions {
  audioOnly?: boolean
  searchedAudioProviders?: Set<MusicSearchProvider>
  rejectedAudioIds?: ReadonlySet<string>
}

export async function lookupMissingTrack(item: ImportItemInput, album: string | undefined, blocked: BlockedProviders, current: () => boolean, options: LookupOptions = {}) {
  const choices: MissingChoice[] = []
  let partial = false
  if (!item.title || !item.artists?.length)
    return { choices, partial }
  const query = Array.from([...item.artists, item.title].join(' ')).slice(0, 200).join('')
  async function attempt(provider: Provider, run: () => Promise<void>) {
    if (!current()) return
    if (blocked.has(provider)) {
      partial = true
      return
    }
    try {
      if (!await waitForForegroundPlayback(current)) return
      await run()
    } catch {
      partial = true
      // Do not hit an unhealthy/rate-limited service for every remaining row.
      blocked.add(provider)
    }
  }

  if (!options.audioOnly) {
    await attempt('deezer', async () => {
      const result = await discoverCatalog({ q: query, scope: 'recording', offset: 0 })
      if (!result) throw new Error('Metadata unavailable')
      for (const track of result.tracks ?? []) {
        const artists = discoveryArtists(track)
        if (sameRecording(item, track.title, artists, track.duration_ms))
          choices.push({ kind: 'discovery', id: track.id, title: track.title, artists, album: track.album?.title, length: track.duration_ms, artwork: track.album?.artwork })
      }
      if (result.partial) throw new Error('Partial metadata')
    })
    if (!hasSufficientChoice(choices, album) || partial) await attempt('musicbrainz', async () => {
      const result = await searchMetadata(item.title!, 'recording', item.artists![0])
      if (!result || result.stale) throw new Error('Metadata unavailable')
      for (const track of result.data?.recordings ?? []) {
        const artists = track['artist-credit'].map(credit => credit.name)
        const canonical = track['artist-credit'].map(credit => credit.artist?.name ?? credit.name)
        if (!sameRecording(item, track.title, artists, track.length) && !sameRecording(item, track.title, canonical, track.length)) continue
        for (const release of track.releases.filter(release => !release.status || release.status === 'Official')) {
          choices.push({ kind: 'release', id: release.id, title: track.title, artists, album: release.title, length: track.length, versionHint: track.disambiguation || undefined })
        }
      }
    })
  }

  // Only fall back to audio searches when neither metadata catalog has a
  // match. Without reliable credits we cannot create a canonical recording.
  if (!choices.length) {
    for (const provider of ['soundcloud', 'youtube_music', 'youtube'] as const) {
      if (!current()) break
      if (options.searchedAudioProviders?.has(provider)) continue
      await attempt(provider, async () => {
        const tracks = await searchMusic(provider, query)
        for (const track of tracks ?? []) {
          const artists = track.artists ?? []
          if (!track.duration_ms || !sameRecording(item, track.title, artists, track.duration_ms)) continue
          const id = `${track.provider}:${track.external_id}`
          if (options.rejectedAudioIds?.has(id)) continue
          choices.push({ kind: 'audio', id, title: track.title, artists, length: track.duration_ms, source: track })
        }
      })
      if (!current()) break
      options.searchedAudioProviders?.add(provider)
      // A matching candidate is enough until the user checks its availability.
      if (choices.length) break
    }
  }

  const sorted: MissingChoice[] = []
  for (const choice of choices) {
    if (sorted.some(previous => previous.kind === choice.kind && previous.id === choice.id)) continue
    // Collapse duplicate display entries only across metadata catalogs, never
    // distinct versions or separate editions from the same provider.
    if (sorted.some(previous => equivalentEdition(previous, choice))) continue
    sorted.push(choice)
  }
  if (album) sorted.sort((a, b) => Number(normalize(b.album ?? '') === normalize(album)) - Number(normalize(a.album ?? '') === normalize(album)))
  return { choices: sorted.slice(0, 12), partial }
}
