import type { CatalogTrack } from '../../../shared/platform'
import type { PlaybackTrack } from './usePlaybackContext'

export function catalogPlaybackTracks(
  recordings: readonly CatalogTrack[],
  options?: { searchUnregistered?: boolean },
): Extract<PlaybackTrack, { kind: 'catalog' }>[] {
  return recordings.map(recording => ({
    kind: 'catalog',
    recording,
    ...(options?.searchUnregistered ? { searchUnregistered: true } : {}),
  }))
}
