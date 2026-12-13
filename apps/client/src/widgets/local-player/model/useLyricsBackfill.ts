import type { Ref } from 'vue'
import type { LyricsQuery } from '../../../features/lyrics'
import type { DownloadItem } from '../../../shared/platform'
import { onMounted, onUnmounted, watch } from 'vue'
import { planLyricsBackfill, resolveLyrics } from '../../../features/lyrics'
import { lyricsBackfillActivity, lyricsBackfillWait } from '../../../shared/platform/lyrics-activity'

const RETRY_MS = 60_000
const BATCH_SIZE = 40

export function downloadLyricsQuery(item: DownloadItem): LyricsQuery | undefined {
  const title = item.title.trim()
  const artist = item.artist?.trim()
  if (!title || !artist || !item.duration_ms || item.duration_ms <= 0) return undefined
  return {
    recording_id: item.recording_id,
    title,
    artist,
    ...(item.album?.trim() ? { album: item.album.trim() } : {}),
    duration_ms: item.duration_ms,
    ...(item.version_kind && item.version_kind !== 'unknown' ? { version_kind: item.version_kind } : {}),
  }
}

/** Reconcile existing and new downloads without blocking playback or audio jobs. */
export function useLyricsBackfill(items: Ref<DownloadItem[]>, activeLoading: Ref<boolean>, profile: () => string) {
  const nextCheck = new Map<string, number>()
  let timer: ReturnType<typeof setInterval> | undefined
  let disposed = false
  let running = false
  let generation = 0
  let waitUntil = 0
  watch(profile, () => {
    generation++
    nextCheck.clear()
    waitUntil = 0
    lyricsBackfillWait.value = undefined
    lyricsBackfillActivity.value = undefined
  })

  async function tick() {
    if (disposed || running || activeLoading.value || !navigator.onLine || Date.now() < waitUntil) return
    if (lyricsBackfillWait.value?.profile === profile()) lyricsBackfillWait.value = undefined
    const candidates = items.value.map((item) => {
      // An incomplete download must still reach the native planner so it
      // can report why no safe lookup is possible instead of silently
      // leaving it in the queued count forever.
      const query = downloadLyricsQuery(item) ?? {
        recording_id: item.recording_id,
        title: item.title.trim(),
        artist: item.artist?.trim() ?? '',
        ...(item.duration_ms > 0 ? { duration_ms: item.duration_ms } : {}),
      }
      return { query, key: JSON.stringify([query, item.saved_at]) }
    })
    // Give untouched tracks priority over retries so a failing provider
    // cannot starve the rest of the library.
    const fresh = candidates.filter(item => !nextCheck.has(item.key))
    const due = candidates.filter(item => nextCheck.has(item.key) && (nextCheck.get(item.key) ?? 0) <= Date.now())
    const batch = [...fresh, ...due].slice(0, BATCH_SIZE)
    if (!batch.length) return
    running = true
    const scope = profile()
    const request = generation
    try {
      const plan = await planLyricsBackfill(batch.map(item => item.query))
      if (disposed || generation !== request) return
      plan.deferred_until.forEach((deadline, index) => {
        const item = batch[index]
        if (item) nextCheck.set(item.key, deadline)
      })
      if (plan.wait_ms > 0) {
        waitUntil = Date.now() + plan.wait_ms
        lyricsBackfillWait.value = { profile: scope, until: waitUntil }
        return
      }
      const candidate = batch[plan.deferred_until.length]
      if (!candidate?.query.recording_id || activeLoading.value) return
      const { query, key } = candidate
      const activity = { profile: scope, recordingId: candidate.query.recording_id }
      lyricsBackfillActivity.value = activity
      try {
        const result = await resolveLyrics(query)
        if (disposed || generation !== request) return
        // The native database owns the actual retry/negative-cache deadline.
        // Recheck it rather than guessing a new deadline from a UI response.
        nextCheck.set(key, result.text?.format === 'lrc' && result.cached ? Number.POSITIVE_INFINITY
          : Date.now() + RETRY_MS)
      } catch {
        if (!disposed && generation === request) nextCheck.set(key, Date.now() + RETRY_MS)
      } finally {
        if (lyricsBackfillActivity.value === activity) lyricsBackfillActivity.value = undefined
      }
    } catch {
      if (!disposed && generation === request) waitUntil = Date.now() + RETRY_MS
    } finally {
      running = false
    }
  }

  function retry() {
    nextCheck.clear()
    void tick()
  }
  onMounted(() => {
    timer = setInterval(tick, 2500)
    window.addEventListener('meowwave:lyrics-retry', retry)
  })
  onUnmounted(() => {
    disposed = true
    if (lyricsBackfillActivity.value?.profile === profile()) lyricsBackfillActivity.value = undefined
    if (lyricsBackfillWait.value?.profile === profile()) lyricsBackfillWait.value = undefined
    clearInterval(timer)
    window.removeEventListener('meowwave:lyrics-retry', retry)
  })
}
