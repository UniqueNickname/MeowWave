/**
 * Lyrics workspace composable (docs/LYRICS.md, ADR-13).
 *
 * Subscribes to the playback position, selects the current line, auto-scrolls
 * to it, seeks by click within the known duration, and pauses auto-scroll
 * during manual scrolling with a return when the manual scroll settles.
 * Plain/LRC/empty/error states are handled; offline reads only permitted
 * cached text (ADR-13, docs/LYRICS.md).
 */

import { computed, ref, watch, type Ref } from 'vue'
import type {
  LyricsErrorCode,
  LyricsFormat,
  LyricsLine,
  LyricsPositionSubscription,
  LyricsQuery,
  LyricsText,
} from './types'
import { resolveLyrics, readOfflineLyrics } from './api'

/**
 * Select the current line: the last marker ≤ effective position, adjusted by
 * the signed user offset (docs/LYRICS.md). A positive offset pushes the
 * effective position forward; a negative offset pulls it back. For plain
 * text there are no timestamps, so the current line is the first line.
 */
export function selectCurrentLine(
  text: LyricsText | null,
  position_ms: number,
  user_offset_ms: number,
): LyricsLine | null {
  if (!text) return null
  const effective = position_ms + user_offset_ms
  if (text.format === 'plain') {
    // Plain text has no timestamps; the current line is the first line.
    return text.lines[0] ?? null
  }
  // Last marker ≤ effective position; equal timestamps keep original order.
  let candidate: LyricsLine | null = null
  for (const line of text.lines) {
    if (line.timestamp_ms !== undefined && line.timestamp_ms <= effective) {
      candidate = line
    }
  }
  return candidate
}

/**
 * Clamp a seek position to the known duration (docs/LYRICS.md: seek by line
 * positions the playback and is clipped by duration). Returns the clamped
 * position; when duration is unknown, the position is returned as-is.
 */
export function clampSeek(position_ms: number, duration_ms?: number): number {
  if (duration_ms === undefined) return position_ms
  return Math.max(0, Math.min(position_ms, duration_ms))
}

export function useLyricsWorkspace(
  query: LyricsQuery,
  position: Ref<LyricsPositionSubscription>,
) {
  const text = ref<LyricsText | null>(null)
  const error = ref<LyricsErrorCode | null>(null)
  const offlineCached = ref(false)
  const autoScrollPaused = ref(false)
  const manualScrollOffset = ref(0)

  // Resolve the lyrics through the native adapter. Disabled providers and
  // license denials produce stable error codes; no network call is made.
  void resolveLyrics(query)
    .then((response) => {
      text.value = response.text
      error.value = response.error
    })
    .catch(() => {
      error.value = 'LYRICS_PROVIDER_DISABLED'
    })

  // Offline cache: read only permitted cached text (ADR-13, docs/LYRICS.md).
  void readOfflineLyrics(query.external_id ?? query.title)
    .then((cached) => {
      offlineCached.value = cached !== null
      if (cached && !text.value) text.value = cached
    })
    .catch(() => {
      offlineCached.value = false
    })

  const currentLine = computed<LyricsLine | null>(() => {
    // The current line follows the playback position with the user offset.
    // Manual scrolling pauses auto-scroll but does not change the selected
    // line; the line is still computed from the playback position.
    return selectCurrentLine(
      text.value,
      position.value.position_ms,
      position.value.user_offset_ms,
    )
  })

  const format = computed<LyricsFormat | null>(() => text.value?.format ?? null)

  const seekSupported = computed(() => {
    // Seek is supported when the text has timestamps (LRC) and a known
    // duration is available (docs/LYRICS.md).
    return text.value?.format === 'lrc' && position.value.duration_ms !== undefined
  })

  /**
   * Seek by click: position the playback at the clicked line's timestamp,
   * clamped to the known duration (docs/LYRICS.md). Returns the clamped
   * position. Plain text has no timestamps, so seek is not supported.
   */
  function seekByLine(line: LyricsLine): number {
    const timestamp = line.timestamp_ms
    if (timestamp === undefined) return position.value.position_ms
    return clampSeek(timestamp, position.value.duration_ms)
  }

  /**
   * Auto-scroll: the scroll target tracks the current line. When manual
   * scrolling is active, the target is held (auto-scroll paused); when the
   * manual scroll settles, the target resumes tracking the current line
   * (docs/LYRICS.md: ручная прокрутка временно останавливает автоскролл).
   */
  const autoScrollTarget = computed<number>(() => {
    if (autoScrollPaused.value) return manualScrollOffset.value
    const line = currentLine.value
    return line?.timestamp_ms ?? 0
  })

  /**
   * Pause auto-scroll: hold the scroll target at the current manual offset
   * (docs/LYRICS.md). The current line is still computed from the playback
   * position, but the scroll target stops tracking it.
   */
  function pauseAutoScroll(offset: number) {
    manualScrollOffset.value = offset
    autoScrollPaused.value = true
  }

  /**
   * Resume auto-scroll: the scroll target resumes tracking the current line
   * (docs/LYRICS.md: при возврате автоскролл resumes).
   */
  function resumeAutoScroll() {
    autoScrollPaused.value = false
    manualScrollOffset.value = 0
  }

  // Subscription to playback position: when the position changes, the auto-
  // scroll target follows the current line unless manual scrolling has
  // paused it.
  watch(() => position.value.position_ms, () => {
    // The watch only tracks the position; the auto-scroll target is computed
    // from the current line and the pause flag.
  })

  return {
    text,
    error,
    offlineCached,
    autoScrollPaused,
    currentLine,
    format,
    seekSupported,
    autoScrollTarget,
    seekByLine,
    pauseAutoScroll,
    resumeAutoScroll,
  }
}

export type LyricsWorkspace = ReturnType<typeof useLyricsWorkspace>