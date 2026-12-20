import type { ExternalTrack, MusicSearchProvider, SourceAction } from '../../../shared/platform'
import type { MusicTraceTrack } from '../../../shared/platform/music'
import { checkMusicSource, searchMusic } from '../../../shared/platform'

// The native process is single-flight. Serialize across component lifetimes too;
// obsolete queued requests must not start a process for a superseded query.
let tail = Promise.resolve()

export function queueSearch(provider: MusicSearchProvider, query: string, isCurrent: () => boolean, generation?: number, traceTrack?: MusicTraceTrack, expectedTitles?: string[], search = searchMusic) {
  const result = tail.then(() => isCurrent() ? search(provider, query, generation, traceTrack, expectedTitles) : undefined)
  tail = result.then(() => {}, () => {})
  return result
}

export function queueSourceCheck(track: ExternalTrack, isCurrent: () => boolean, traceTrack?: MusicTraceTrack, operation?: SourceAction) {
  const result = tail.then(() => isCurrent() ? checkMusicSource(track, false, traceTrack, operation) : undefined)
  tail = result.then(() => {}, () => {})
  return result
}
