import type { ContextItem, PlaybackTrack, usePlaybackContext } from '../../../entities/playback-queue'
import type { DownloadItem, ExternalTrack } from '../../../shared/platform'
import { computed, onScopeDispose, watch } from 'vue'
import { playbackTrackKey } from '../../../entities/playback-queue'
import { resolveDiscoveryTrack } from '../../../features/discover-music'
import { checkMusicSource } from '../../../shared/platform'
import { readDiscoveryRecording } from '../../../shared/platform/catalog'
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
    const known = await readDiscoveryRecording(track.track.id).catch(() => null)
    if (!current()) return false
    if (known?.id && await prefetchCatalogSource(known.id, generation, false).catch(() => false)) return current()
    if (!current()) return false
    // The existing resolver matches versions and caches a descriptor. Its
    // acceptance callback only probes availability, never opens or saves audio.
    let source: ExternalTrack | undefined
    const resolved = await resolveDiscoveryTrack(track.track, async (candidate) => {
      if (!current() || !await checkMusicSource(candidate)) return false
      source = candidate
      return current()
    }, current, generation)
    return resolved && source ? source : false
  }
  return true
}

export function sourcePrefetchCandidates(items: readonly ContextItem[], state: PrefetchState, currentKey?: string) {
  const downloadedDiscovery = new Set(state.downloads.flatMap(item => [
    ...(item.discovery_track_id ? [item.discovery_track_id] : []),
    ...(item.identity_keys ?? []).filter(key => key.startsWith('discovery:')).map(key => key.slice(10)),
  ]))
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
  const prepared = new Map<string, ExternalTrack>()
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
      prepared.clear()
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
      .catch((error: unknown) => {
        if (current()) console.warn('[music] queue source preparation failed', key, error)
        return false
      })
      .then((resolved) => {
        if (!current()) return
        if (typeof resolved === 'object') prepared.set(key, resolved)
        if (!resolved) console.warn('[music] queue source not ready; will retry', key)
        attempted.set(key, resolved ? Infinity : Date.now() + 30_000)
      })
      .finally(() => {
        running = false
        schedule()
      })
  }

  watch(() => JSON.stringify([scope.value, state().generation, playback.sequence.currentId.value,
    candidates.value.map(item => playbackTrackKey(item.track))]), schedule, { immediate: true, flush: 'post' })
  function takePreparedSource(track: PlaybackTrack) {
    if (attemptedScope !== scope.value) return undefined
    const key = playbackTrackKey(track)
    const source = prepared.get(key)
    prepared.delete(key)
    return source
  }

  onScopeDispose(() => {
    disposed = true
    clearTimeout(retryTimer)
    prepared.clear()
  })
  return { takePreparedSource }
}
