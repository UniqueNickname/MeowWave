import type { DiscoveryTrack, ExternalTrack, ImportItemInput, MusicSearchProvider } from '../../../shared/platform'
import { discoverCatalog, searchMetadata, searchMusic } from '../../../shared/platform'

export interface MissingChoice {
  kind: 'release' | 'discovery' | 'audio'
  id: string
  title: string
  artists: string[]
  album?: string | null
  length?: number | null
  source?: ExternalTrack
}

type Provider = 'musicbrainz' | 'deezer' | MusicSearchProvider
export type BlockedProviders = Set<Provider>

function normalize(value: string) {
  return value.normalize('NFKC').trim().toLowerCase()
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
      await run()
    } catch {
      partial = true
      // Do not hit an unhealthy/rate-limited service for every remaining row.
      blocked.add(provider)
    }
  }

  if (!options.audioOnly) {
    await attempt('musicbrainz', async () => {
      const result = await searchMetadata(item.title!, 'recording', item.artists![0])
      if (!result || result.stale) throw new Error('Metadata unavailable')
      for (const track of result.data?.recordings ?? []) {
        const artists = track['artist-credit'].map(credit => credit.name)
        if (!sameRecording(item, track.title, artists, track.length)) continue
        for (const release of track.releases.filter(release => !release.status || release.status === 'Official')) {
          choices.push({ kind: 'release', id: release.id, title: track.title, artists, album: release.title, length: track.length })
        }
      }
    })
    await attempt('deezer', async () => {
      const result = await discoverCatalog({ q: query, scope: 'recording', offset: 0 })
      if (!result) throw new Error('Metadata unavailable')
      for (const track of result.tracks ?? []) {
        const artists = discoveryArtists(track)
        if (sameRecording(item, track.title, artists, track.duration_ms))
          choices.push({ kind: 'discovery', id: track.id, title: track.title, artists, album: track.album?.title, length: track.duration_ms })
      }
      if (result.partial) throw new Error('Partial metadata')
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

  const sorted = [...new Map(choices.map(choice => [`${choice.kind}:${choice.id}`, choice])).values()]
  if (album) sorted.sort((a, b) => Number(normalize(b.album ?? '') === normalize(album)) - Number(normalize(a.album ?? '') === normalize(album)))
  return { choices: sorted.slice(0, 12), partial }
}
