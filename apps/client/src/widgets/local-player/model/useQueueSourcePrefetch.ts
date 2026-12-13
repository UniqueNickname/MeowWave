import type { ContextItem, PlaybackTrack, usePlaybackContext } from '../../../entities/playback-queue'
import type { DownloadItem } from '../../../shared/platform'
import { computed, onScopeDispose, watch } from 'vue'
import { downloadDiscoveryId, playbackTrackKey } from '../../../entities/playback-queue'
import { resolveDiscoveryTrack } from '../../../features/discover-music'
import { checkMusicSource } from '../../../shared/platform'
import { prefetchCatalogSource } from '../../../shared/platform/music'

interface PrefetchState {
  profile: string
  generation?: number
  downloaded: ReadonlySet<string>
  downloads: DownloadItem[]
}

async function prepareSource(track: PlaybackTrack, generation: number, current: () => boolean) {
  if (track.kind === 'catalog') {
    return prefetchCatalogSource(track.recording.id, generation)
  } else if (track.kind === 'discovery') {
    // The existing resolver matches versions and caches a descriptor. Its
    // acceptance callback only probes availability, never opens or saves audio.
    return resolveDiscoveryTrack(track.track, candidate => current()
      ? checkMusicSource(candidate, true) : Promise.resolve(false), current, generation)
  }
  return true
}

export function sourcePrefetchCandidates(items: readonly ContextItem[], state: PrefetchState, currentKey?: string) {
  const downloadedDiscovery = new Set(state.downloads.map(downloadDiscoveryId))
  const seen = new Set(currentKey ? [currentKey] : [])
  return items.filter(({ track }) => {
    const key = playbackTrackKey(track)
    if (seen.has(key)) return false
    seen.add(key)
    if (track.kind === 'catalog') return !state.downloaded.has(track.recording.id)
    if (track.kind === 'discovery') return !downloadedDiscovery.has(track.track.id)
    return false // An external queue entry already has its stable descriptor.
  })
}

/** One source at a time, in actual playback order, independent of the player UI. */
export function useQueueSourcePrefetch(
  playback: ReturnType<typeof usePlaybackContext>,
  state: () => PrefetchState,
  prepare = prepareSource,
) {
  let disposed = false
  let running = false
  let attemptedScope = ''
  let attempted = new Map<string, number>()
  let retryTimer: ReturnType<typeof setTimeout> | undefined
  const scope = computed(() => JSON.stringify([state().profile, playback.revision.value]))
  const candidates = computed(() => {
    const current = playback.items.value.find(item => item.id === playback.sequence.currentId.value)
    return sourcePrefetchCandidates(playback.sequence.upcomingItems.value, state(), current && playbackTrackKey(current.track))
  })

  function schedule() {
    if (disposed || running) return
    clearTimeout(retryTimer)
    if (attemptedScope !== scope.value) {
      attemptedScope = scope.value
      attempted = new Map()
    }
    const generation = state().generation
    if (generation === undefined || !playback.sequence.currentId.value) return
    const now = Date.now()
    const item = candidates.value.find(item => (attempted.get(playbackTrackKey(item.track)) ?? 0) <= now)
    if (!item) {
      const retryAt = Math.min(...candidates.value.map(item => attempted.get(playbackTrackKey(item.track)) ?? now))
      if (Number.isFinite(retryAt)) retryTimer = setTimeout(schedule, Math.max(0, retryAt - now))
      return
    }
    const key = playbackTrackKey(item.track)
    const requestScope = scope.value
    const current = () => !disposed && requestScope === scope.value && generation === state().generation
      && candidates.value.some(item => playbackTrackKey(item.track) === key)
    running = true
    void Promise.resolve().then(() => current() ? prepare(item.track, generation, current) : false)
      .catch(() => false)
      .then((resolved) => {
        if (current()) attempted.set(key, resolved ? Infinity : Date.now() + 15 * 60 * 1000)
      })
      .finally(() => {
        running = false
        schedule()
      })
  }

  watch(() => JSON.stringify([scope.value, state().generation, playback.sequence.currentId.value,
    candidates.value.map(item => playbackTrackKey(item.track))]), schedule, { immediate: true, flush: 'post' })
  onScopeDispose(() => {
    disposed = true
    clearTimeout(retryTimer)
  })
}
