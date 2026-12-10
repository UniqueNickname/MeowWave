import type { PlaybackTrack } from '../../../entities/playback-queue'
import type { AudioSnapshot } from '../../../shared/platform'

/** Present the selected track before native source resolution completes. */
export function pendingTrack(entry: PlaybackTrack, volume: number): AudioSnapshot {
  const track = entry.kind === 'catalog' ? entry.recording : entry.track
  return {
    title: track.title,
    state: 'loading',
    position_ms: 0,
    duration_ms: track.duration_ms ?? null,
    can_seek: false,
    volume,
  }
}
