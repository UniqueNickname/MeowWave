import type { InjectionKey } from 'vue'
import type { CatalogDestination, DiscoveryDestination } from '../../../shared/platform'
import type { PlaybackTrack } from './usePlaybackContext'
import { inject, provide } from 'vue'

export type TrackDestination = CatalogDestination | DiscoveryDestination
export interface TrackMenuTarget {
  title: string
  track?: PlaybackTrack
  recordingId?: string
  artistText?: string
  album?: TrackDestination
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
    return { title: track.recording.title, track, recordingId: track.recording.id, artistText: track.recording.artists.map(artist => artist.name).join(', '), album }
  }
  return { title: track.track.title, track, artistText: track.kind === 'discovery' ? track.track.artist.name : track.track.channel ?? undefined, album }
}
