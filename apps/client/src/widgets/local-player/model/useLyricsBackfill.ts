import type { Ref } from 'vue'
import type { LyricsQuery } from '../../../features/lyrics'
import type { DownloadItem } from '../../../shared/platform'
import { onMounted, onUnmounted } from 'vue'
import { resolveLyrics } from '../../../features/lyrics'

const RETRY_MS = 60_000
const MISSING_MS = 30 * 24 * 60 * 60 * 1000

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
export function useLyricsBackfill(items: Ref<DownloadItem[]>, activeLoading: Ref<boolean>) {
  const nextCheck = new Map<string, number>()
  let timer: ReturnType<typeof setInterval> | undefined
  let disposed = false
  let running = false

  async function tick() {
    if (disposed || running || activeLoading.value || !navigator.onLine) return
    const query = items.value.map(downloadLyricsQuery).find(candidate => candidate
      && (nextCheck.get(JSON.stringify(candidate)) ?? 0) <= Date.now())
    if (!query) return
    const key = JSON.stringify(query)
    running = true
    try {
      const result = await resolveLyrics(query)
      nextCheck.set(key, result.text?.format === 'lrc' ? Number.POSITIVE_INFINITY
        : Date.now() + (result.error ? RETRY_MS : MISSING_MS))
    } catch {
      nextCheck.set(key, Date.now() + RETRY_MS)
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
    clearInterval(timer)
    window.removeEventListener('meowwave:lyrics-retry', retry)
  })
}
