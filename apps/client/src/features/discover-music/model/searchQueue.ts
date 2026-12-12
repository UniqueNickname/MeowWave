import type { ExternalTrack, MusicSearchProvider } from '../../../shared/platform'
import { checkMusicSource, searchMusic } from '../../../shared/platform'

// The native process is single-flight. Serialize across component lifetimes too;
// obsolete queued requests must not start a process for a superseded query.
let tail = Promise.resolve()

export function queueSearch(provider: MusicSearchProvider, query: string, isCurrent: () => boolean, generation?: number) {
  const result = tail.then(() => isCurrent() ? searchMusic(provider, query, generation) : undefined)
  tail = result.then(() => {}, () => {})
  return result
}

export function queueSourceCheck(track: ExternalTrack, isCurrent: () => boolean) {
  const result = tail.then(() => isCurrent() ? checkMusicSource(track) : undefined)
  tail = result.then(() => {}, () => {})
  return result
}
