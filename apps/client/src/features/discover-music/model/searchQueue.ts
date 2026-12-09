import type { MusicSearchProvider } from '../../../shared/platform'
import { searchMusic } from '../../../shared/platform'

// The native process is single-flight. Serialize across component lifetimes too;
// obsolete queued requests must not start a process for a superseded query.
let tail = Promise.resolve()

export function queueSearch(provider: MusicSearchProvider, query: string, isCurrent: () => boolean) {
  const result = tail.then(() => isCurrent() ? searchMusic(provider, query) : undefined)
  tail = result.then(() => {}, () => {})
  return result
}
