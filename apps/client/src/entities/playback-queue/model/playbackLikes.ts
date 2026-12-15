import type { InjectionKey } from 'vue'
import type { CatalogTrack } from '../../../shared/platform'
import type { PlaybackTrack } from './usePlaybackContext'
import { inject, onScopeDispose, provide } from 'vue'
import { readDiscoveryRecording, readPlayerRecording } from '../../../shared/platform/catalog'
import { playbackTrackKey } from './usePlaybackContext'

interface PlaybackLikes {
  state: (recording: CatalogTrack) => CatalogTrack['like']
  toggle: (recording: CatalogTrack) => void
  saving: () => boolean
  revision: () => number
}

function createContext(likes: PlaybackLikes) {
  let version = likes.revision()
  const cache = new Map<string, Promise<CatalogTrack | null>>()
  let tail = Promise.resolve()
  let disposed = false
  onScopeDispose(() => { disposed = true; cache.clear() })

  function resolve(track: PlaybackTrack) {
    if (track.kind === 'catalog') return Promise.resolve(track.recording)
    const current = likes.revision()
    if (version !== current) {
      version = current
      cache.clear()
    }
    const key = playbackTrackKey(track)
    const existing = cache.get(key)
    if (existing) return existing
    // Native reads use the same profile database; serialize and deduplicate them.
    const request = tail.then(async () => {
      if (disposed || current !== likes.revision()) return null
      return track.kind === 'discovery'
        ? readDiscoveryRecording(track.track.id)
        : readPlayerRecording(undefined, track.track)
    }).catch(() => null)
    cache.set(key, request)
    while (cache.size > 500) cache.delete(cache.keys().next().value!)
    tail = request.then(() => undefined)
    return request
  }
  return { ...likes, resolve }
}

const key: InjectionKey<ReturnType<typeof createContext>> = Symbol('playback-likes')
export function providePlaybackLikes(likes: PlaybackLikes) {
  provide(key, createContext(likes))
}

export function usePlaybackLikes() {
  return inject(key, undefined)
}
