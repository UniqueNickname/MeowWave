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
    await prefetchCatalogSource(track.recording.id, generation)
  } else if (track.kind === 'discovery') {
    // The existing resolver matches versions and caches a descriptor. Its
    // acceptance callback only probes availability, never opens or saves audio.
    await resolveDiscoveryTrack(track.track, candidate => current()
      ? checkMusicSource(candidate, true) : Promise.resolve(false), current, generation)
  }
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
  let attempted = new Set<string>()
  const scope = computed(() => JSON.stringify([state().profile, playback.revision.value]))
  const candidates = computed(() => {
    const current = playback.items.value.find(item => item.id === playback.sequence.currentId.value)
    return sourcePrefetchCandidates(playback.sequence.upcomingItems.value, state(), current && playbackTrackKey(current.track))
  })

  function schedule() {
    if (disposed || running) return
    if (attemptedScope !== scope.value) {
      attemptedScope = scope.value
      attempted = new Set()
    }
    const generation = state().generation
    if (generation === undefined || !playback.sequence.currentId.value) return
    const item = candidates.value.find(item => !attempted.has(playbackTrackKey(item.track)))
    if (!item) return
    const key = playbackTrackKey(item.track)
    const requestScope = scope.value
    const current = () => !disposed && requestScope === scope.value && generation === state().generation
      && candidates.value.some(item => playbackTrackKey(item.track) === key)
    running = true
    void Promise.resolve().then(() => current() ? prepare(item.track, generation, current) : undefined)
      .catch(() => undefined)
      .finally(() => {
        if (current()) attempted.add(key)
        running = false
        schedule()
      })
  }

  watch(() => JSON.stringify([scope.value, state().generation, playback.sequence.currentId.value,
    candidates.value.map(item => playbackTrackKey(item.track))]), schedule, { immediate: true, flush: 'post' })
  onScopeDispose(() => { disposed = true })
}
