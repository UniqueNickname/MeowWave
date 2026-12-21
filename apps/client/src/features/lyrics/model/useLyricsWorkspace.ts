/**
 * Lyrics workspace composable (docs/LYRICS.md, ADR-13).
 *
 * Subscribes to the playback position, selects the current line, auto-scrolls
 * to it, seeks by click within the known duration, and pauses auto-scroll
 * during manual scrolling with a return when the manual scroll settles.
 * Plain/LRC/empty/error states are handled; offline reads only permitted
 * cached text (ADR-13, docs/LYRICS.md).
 */

import type { MaybeRefOrGetter, Ref } from 'vue'
import type { NativeLyricsResponse } from './api'
import type {
  LyricsErrorCode,
  LyricsFormat,
  LyricsLine,
  LyricsPositionSubscription,
  LyricsQuery,
  LyricsRows,
} from './types'
import { computed, ref, shallowRef, toValue, watch } from 'vue'
import { useLyricsAlignment } from './alignment'
import { resolveLyrics } from './api'
import { useLyricsEdit } from './edit'
import { automaticVariant, preferenceKey, readLyricsPreference, saveLyricsPreference } from './preferences'
import { lineMarkers, lyricFrame } from './timing'

export { selectCurrentLine } from './timing'

/**
 * Clamp a seek position to the known duration (docs/LYRICS.md: seek by line
 * positions the playback and is clipped by duration). Returns the clamped
 * position; when duration is unknown, the position is returned as-is.
 */
export function clampSeek(position_ms: number, duration_ms?: number): number {
  if (duration_ms === undefined) return Math.max(0, position_ms)
  return Math.max(0, Math.min(position_ms, duration_ms))
}

export function useLyricsWorkspace(
  query: MaybeRefOrGetter<LyricsQuery | undefined>,
  position: Ref<LyricsPositionSubscription>,
  profile: MaybeRefOrGetter<string> = '',
) {
  const error = ref<LyricsErrorCode | null>(null)
  const loading = ref(false)
  const attempt = ref(0)
  const autoScrollPaused = ref(false)
  const manualScrollOffset = ref(0)
  const timingStepMs = 100
  const observing = ref(0)
  const queryKey = computed(() => JSON.stringify([toValue(profile), toValue(query)]))
  const savedKey = computed(() => preferenceKey(toValue(query)))
  const owner = computed(() => toValue(profile))
  const result = shallowRef<{ key: string; response: NativeLyricsResponse }>()
  const preferred = ref(automaticVariant)

  watch([owner, savedKey], ([scope, key]) => {
    preferred.value = readLyricsPreference(scope, key) ?? automaticVariant
  }, { immediate: true, flush: 'sync' })
  watch(queryKey, () => {
    if (!savedKey.value) preferred.value = automaticVariant
  }, { flush: 'sync' })

  const response = computed(() => result.value?.key === queryKey.value ? result.value.response : undefined)
  const providerVariants = computed(() => response.value?.variants ?? [])
  const alignmentQuery = computed(() => {
    const track = toValue(query)
    const loaded = response.value
    if (!track?.recording_id || !loaded || loaded.error) return undefined
    if (providerVariants.value.some(variant => variant.source === 'lrclib' && variant.cached && variant.text.lines.length))
      return track
    if (!providerVariants.value.length && loaded.cached && loaded.provider !== 'lrc_red' && loaded.text?.lines.length)
      return track
    return undefined
  })
  const alignment = useLyricsAlignment(queryKey, alignmentQuery, observing)
  const variants = computed(() => {
    const candidate = alignment.status.value?.candidate
    return candidate?.source === 'local_alignment' ? [...providerVariants.value, candidate] : providerVariants.value
  })
  const chosen = computed(() => variants.value.find(variant => variant.id === preferred.value))
  const automatic = computed(() => providerVariants.value.find(variant => variant.id === response.value?.automatic_id))
  const currentVariant = computed(() => chosen.value ?? automatic.value ?? providerVariants.value[0])
  const original = computed(() => currentVariant.value?.text ?? response.value?.text ?? null)
  const editScope = computed(() => JSON.stringify([queryKey.value, currentVariant.value?.id ?? null]))
  const editTarget = computed(() => {
    const track = toValue(query)
    const variant = currentVariant.value
    if (!track?.recording_id || !variant || !variant.cached
      || !['lrclib', 'local_alignment'].includes(variant.source) || !variant.id.startsWith(`${variant.source}:`)) return undefined
    return {
      query: { ...track, recording_id: track.recording_id },
      variantId: variant.id,
      original: variant.text,
    }
  })
  const edit = useLyricsEdit(editScope, editTarget, observing)
  const timingOffset = edit.offset
  const effectiveOffset = computed(() => position.value.user_offset_ms + timingOffset.value)
  const text = computed(() => {
    const base = original.value
    const changed = edit.status.value?.eligible && edit.status.value.lines
    if (!base || !changed || changed.length !== base.lines.length) return base
    return { ...base, lines: base.lines.map((line, index) => changed[index] === line.text ? line : { ...line, text: changed[index]! }) }
  })
  const provider = computed(() => currentVariant.value
    ? (currentVariant.value.source === 'lrc_red' ? 'lrc_red' : undefined)
    : response.value?.provider)
  const offlineCached = computed(() => currentVariant.value?.cached ?? response.value?.cached ?? false)
  const localVariantPending = computed(() => preferred.value.startsWith('local_alignment:') && !!alignmentQuery.value && !alignment.settled.value)
  const selectedVariant = computed(() => chosen.value?.id ?? automaticVariant)
  const preferredUnavailable = computed(() => Boolean(response.value && preferred.value !== automaticVariant && !chosen.value && !localVariantPending.value))

  function chooseVariant(id: string) {
    if (id !== automaticVariant && !variants.value.some(variant => variant.id === id)) return
    preferred.value = id
    saveLyricsPreference(owner.value, savedKey.value, id)
    resumeAutoScroll()
  }

  function adjustTiming(direction: -1 | 1) {
    if (text.value?.format !== 'lrc') return
    edit.act({ action: 'shift', delta_ms: direction === 1 ? 100 : -100 })
    resumeAutoScroll()
  }

  function resetTiming() {
    edit.act({ action: 'reset' })
    resumeAutoScroll()
  }

  // A new track or retry invalidates any older in-flight response. Compare
  // metadata rather than object identity: playback snapshots arrive often.
  watch([queryKey, attempt], async ([key], __, onCleanup) => {
    let obsolete = false
    let retryTimer: ReturnType<typeof setTimeout> | undefined
    onCleanup(() => {
      obsolete = true
      clearTimeout(retryTimer)
    })
    function retryLater() {
      retryTimer = setTimeout(() => { if (!obsolete) attempt.value++ }, 60_000)
    }
    const requested = toValue(query)
    result.value = undefined
    error.value = null
    resumeAutoScroll()
    loading.value = Boolean(requested)
    if (!requested) return
    try {
      const response = await resolveLyrics(requested)
      if (obsolete || key !== queryKey.value) return
      result.value = { key, response }
      error.value = response.error
      if (response.error === 'LYRICS_UNAVAILABLE') retryLater()
    } catch {
      if (!obsolete && key === queryKey.value) {
        error.value = 'LYRICS_UNAVAILABLE'
        retryLater()
      }
    } finally {
      if (!obsolete && key === queryKey.value) loading.value = false
    }
  }, { immediate: true })

  function retry() {
    attempt.value++
  }

  const emptyRows: LyricsRows = {}
  const rows = computed<LyricsRows>(() => {
    const source = currentVariant.value?.presentation?.rows ?? emptyRows
    const base = original.value?.lines
    if (!base || !text.value || original.value === text.value) return source
    return Object.fromEntries(Object.entries(source).map(([index, row]) => [
      index,
      text.value?.lines[Number(index)] === base[Number(index)] || !row
        ? row
        : { ...row, words: undefined, annotations: undefined },
    ]))
  })
  const markers = computed(() => lineMarkers(text.value))
  const activeLineIndex = ref(-1)
  const activeWord = ref(-1)
  const currentLine = computed(() => text.value?.format === 'plain' ? text.value.lines[0] ?? null
    : text.value?.lines[activeLineIndex.value] ?? null)
  // Native snapshots arrive every 400 ms. Between them only queue the
  // next real boundary, never a frame loop or a traversal of the whole text.
  // Pause/seek/track changes invalidate the scheduled boundary immediately.
  watch([() => ({ ...position.value }), markers, rows, effectiveOffset, observing], ([sample, markers, rows, offset, observers], _, onCleanup) => {
    let timer: ReturnType<typeof setTimeout> | undefined
    const start = performance.now()
    const base = sample.position_ms + offset - (text.value?.offset_ms ?? 0)
    const limit = Math.min(450, (sample.duration_ms ?? Infinity) - sample.position_ms)
    function update() {
      const elapsed = sample.playing ? Math.min(Math.max(0, limit), performance.now() - start) : 0
      const frame = lyricFrame(markers, rows, base + elapsed)
      activeLineIndex.value = frame.line
      activeWord.value = frame.word
      if (observers && sample.playing && frame.next <= base + limit)
        timer = setTimeout(update, Math.max(1, Math.ceil(frame.next - base - elapsed)))
    }
    update()
    onCleanup(() => clearTimeout(timer))
  }, { immediate: true, flush: 'sync' })

  function observeTiming() {
    observing.value++
    return () => { observing.value-- }
  }

  const format = computed<LyricsFormat | null>(() => text.value?.format ?? null)

  const seekSupported = computed(() => {
    // Seek is supported when the text has timestamps (LRC) and a known
    // duration is available (docs/LYRICS.md).
    return text.value?.format === 'lrc' && position.value.duration_ms !== undefined && position.value.can_seek !== false
  })

  /**
   * Seek by click: position the playback at the clicked line's timestamp,
   * clamped to the known duration (docs/LYRICS.md). Returns the clamped
   * position. Plain text has no timestamps, so seek is not supported.
   */
  function seekByLine(line: LyricsLine, wordStart?: number): number {
    const timestamp = wordStart ?? line.timestamp_ms
    if (timestamp == null) return position.value.position_ms
    return clampSeek(timestamp + (text.value?.offset_ms ?? 0) - effectiveOffset.value, position.value.duration_ms)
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

  return {
    text,
    alignment,
    edit,
    provider,
    variants,
    selectedVariant,
    preferredUnavailable,
    chooseVariant,
    error,
    loading,
    retry,
    offlineCached,
    autoScrollPaused,
    currentLine,
    activeLineIndex,
    activeWord,
    rows,
    observeTiming,
    format,
    seekSupported,
    autoScrollTarget,
    timingOffset,
    timingStepMs,
    adjustTiming,
    resetTiming,
    seekByLine,
    pauseAutoScroll,
    resumeAutoScroll,
  }
}

export type LyricsWorkspace = ReturnType<typeof useLyricsWorkspace>
