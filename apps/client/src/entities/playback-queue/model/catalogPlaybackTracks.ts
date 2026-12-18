import type { CatalogTrack } from '../../../shared/platform'
import type { PlaybackTrack } from './usePlaybackContext'

export function catalogPlaybackTracks(
  recordings: readonly CatalogTrack[],
  options?: { searchUnregistered?: boolean; localOnly?: boolean },
): Extract<PlaybackTrack, { kind: 'catalog' }>[] {
  return recordings.map(recording => ({
    kind: 'catalog',
    recording,
    ...(options?.localOnly ? { localOnly: true } : {}),
    ...(options?.searchUnregistered ? { searchUnregistered: true } : {}),
  }))
}

export function catalogPlaybackSelection(recordings: CatalogTrack[], index: number, saved?: ReadonlySet<string>) {
  const selected = recordings[index]
  if (!selected || (saved && !saved.has(selected.id))) return undefined
  const tracks = saved ? recordings.filter(track => saved.has(track.id)) : recordings
  return { tracks, index: tracks.indexOf(selected) }
}
