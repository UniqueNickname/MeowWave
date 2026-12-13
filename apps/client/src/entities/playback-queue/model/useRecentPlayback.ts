import type { PlaybackTrack } from './usePlaybackContext'
import { shallowRef, watch } from 'vue'
import { readPreference, writePreference } from '../../../shared/preferences'
import { playbackTrackKey } from './usePlaybackContext'

export interface RecentPlayback {
  track: PlaybackTrack
  keys: string[]
}

const MAX_RECENT = 20

export function rememberRecent(items: readonly RecentPlayback[], track: PlaybackTrack, aliases: string[] = []): RecentPlayback[] {
  const keys = new Set([playbackTrackKey(track), ...aliases])
  const matches = items.filter(item => item.keys.some(key => keys.has(key)))
  for (const item of matches) {
    for (const key of item.keys) keys.add(key)
  }
  return [{ track, keys: [...keys] }, ...items.filter(item => !item.keys.some(key => keys.has(key)))].slice(0, MAX_RECENT)
}

function readRecent(key: string): RecentPlayback[] {
  try {
    const value: unknown = JSON.parse(readPreference(key) ?? '[]')
    if (!Array.isArray(value)) return []
    return value.filter((item): item is RecentPlayback => {
      if (!item || !Array.isArray(item.keys) || !item.keys.every((key: unknown) => typeof key === 'string')) return false
      const track = item.track
      if (track?.kind === 'catalog') return typeof track.recording?.id === 'string' && Array.isArray(track.recording.artists)
      if (track?.kind === 'discovery') return typeof track.track?.id === 'string' && typeof track.track.artist?.name === 'string'
      return track?.kind === 'external' && typeof track.track?.external_id === 'string' && typeof track.track.provider === 'string'
    }).slice(0, MAX_RECENT)
  } catch {
    return []
  }
}

export function useRecentPlayback(profile: () => string) {
  const items = shallowRef<RecentPlayback[]>([])
  const key = () => `meowwave.recent-playback.v1:${profile()}`
  watch(profile, () => { items.value = readRecent(key()) }, { immediate: true, flush: 'sync' })

  function remember(track: PlaybackTrack, aliases: string[] = []) {
    // Replaying history must not attribute listening to the original collection.
    const entry = { ...track, listeningContext: undefined }
    items.value = rememberRecent(items.value, entry, aliases)
    writePreference(key(), JSON.stringify(items.value))
  }

  return { items, remember }
}
