import type { InjectionKey } from 'vue'
import type { CatalogDestination, DiscoveryArtist, DiscoveryDestination, DownloadItem } from '../../../shared/platform'
import type { PlaybackTrack } from './usePlaybackContext'
import { inject, provide } from 'vue'
import { discoverCatalog } from '../../../shared/platform'

export type TrackDestination = CatalogDestination | DiscoveryDestination
export interface TrackMenuTarget {
  title: string
  track?: PlaybackTrack
  recordingId?: string
  artistText?: string
  album?: TrackDestination
  artists?: TrackDestination[]
  playlistCover?: { disabled: () => boolean; run: () => void }
  playlistRemove?: { disabled: () => boolean; run: () => void }
  queueActions?: { kind: 'open' | 'up' | 'down' | 'remove'; label: string; disabled?: boolean; run: () => void }[]
}
export type TrackMenuMode = 'actions' | 'artists'
type OpenMenu = (target: TrackMenuTarget, mode: TrackMenuMode) => void
const key: InjectionKey<OpenMenu> = Symbol('track-menu')

export function provideTrackMenu(open: OpenMenu) {
  provide(key, open)
}

export function useTrackMenu() {
  return inject(key, undefined)
}

export function trackMenuTarget(track: PlaybackTrack, album?: TrackDestination): TrackMenuTarget {
  if (track.kind === 'catalog') {
    return {
      title: track.recording.title, track, recordingId: track.recording.id,
      artistText: track.recording.artists.map(artist => artist.name).join(', ') || track.recording.metadata?.artist_label,
      album,
    }
  }
  return { title: track.track.title, track, artistText: track.kind === 'discovery' ? track.track.artist.name : track.track.channel ?? undefined, album }
}

export function resolveCreditDestinations(artists: TrackDestination[], canonical: Record<string, string> = {}): TrackDestination[] {
  const byId = new Map<string, TrackDestination>()
  for (const artist of artists) {
    const id = artist.kind === 'discovery' && artist.scope === 'artist' ? canonical[artist.id] : undefined
    const destination: TrackDestination = id ? { kind: 'artist', id, title: artist.title } : artist
    if (!byId.has(destination.id)) byId.set(destination.id, destination)
  }
  return [...byId.values()]
}

export function discoveryCreditDestinations(artists: DiscoveryArtist[], canonical?: Record<string, string>): TrackDestination[] {
  return resolveCreditDestinations(artists.map(artist => ({
    kind: 'discovery', scope: 'artist', id: artist.id, title: artist.name, artwork: artist.artwork,
  })), canonical)
}

export async function discoveryContributors(track: Extract<PlaybackTrack, { kind: 'discovery' }>['track']): Promise<TrackDestination[]> {
  const result = await discoverCatalog({ scope: 'recording', id: track.id, offset: 0 }).catch(() => undefined)
  const exact = result?.tracks.find(item => item.id === track.id)
  return exact
    ? discoveryCreditDestinations([exact.artist, ...(exact.contributors ?? result?.artists ?? [])], result?.canonical_artists)
    : discoveryCreditDestinations([track.artist, ...(track.contributors ?? [])])
}

const discoveryIdPattern = /^(?:(?:(?:bc|ne|mc)-t-)?[1-9]\d{0,19}|kh-t-[\w/%.,!~+()-]{6,213})$/
const discoveryKeyPattern = /^discovery:(?:(?:(?:bc|ne|mc)-t-)?[1-9]\d{0,19}|kh-t-[\w/%.,!~+()-]{6,213})$/

export function downloadDiscoveryId(item?: DownloadItem): string | undefined {
  if (item?.discovery_track_id && discoveryIdPattern.test(item.discovery_track_id)) return item.discovery_track_id
  const ids = [...new Set((item?.identity_keys ?? []).filter(key => discoveryKeyPattern.test(key)).map(key => key.slice(10)))]
  return ids.length === 1 ? ids[0] : undefined
}

export function downloadedArtist(item?: DownloadItem): TrackDestination | undefined {
  if (!item?.artist || !item.discovery_artist_id) return undefined
  return { kind: 'discovery', scope: 'artist', id: item.discovery_artist_id, title: item.artist }
}

export function downloadedAlbum(item?: DownloadItem): TrackDestination | undefined {
  if (!item?.album) return undefined
  if (item.discovery_album_id) return {
    kind: 'discovery', scope: 'release', id: item.discovery_album_id, title: item.album,
    artwork: item.artwork_key?.startsWith('https://') ? item.artwork_key : undefined,
  }
  if (item.artwork_key && !item.artwork_key.startsWith('https://')) return { kind: 'release', id: item.artwork_key, title: item.album }
  return undefined
}
