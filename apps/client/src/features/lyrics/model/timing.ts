import type { LyricsLine, LyricsRow, LyricsText } from './types'

export interface Marker {
  at: number
  index: number
}

export function lineMarkers(text: LyricsText | null): Marker[] {
  if (text?.format !== 'lrc') return []
  return text.lines.flatMap((line, index) => Number.isFinite(line.timestamp_ms)
    ? [{ at: line.timestamp_ms!, index }]
    : []).sort((a, b) => a.at - b.at || a.index - b.index)
}

function latest<T>(values: readonly T[], position: number, at: (value: T) => number): number {
  let lo = 0
  let hi = values.length
  while (lo < hi) {
    const mid = (lo + hi) >>> 1
    if (at(values[mid]!) <= position) lo = mid + 1
    else hi = mid
  }
  return lo - 1
}

/** Real ends are exclusive. Missing ends keep classic LRC line semantics. */
export function lyricFrame(markers: Marker[], rows: Record<number, LyricsRow>, position: number) {
  const active = latest(markers, position, marker => marker.at)
  const marker = markers[active]
  const details = marker ? rows[marker.index] : undefined
  let next = markers[active + 1]?.at ?? Infinity
  let line = marker?.index ?? -1
  let word = -1
  if (details?.end_ms !== undefined) {
    if (position >= details.end_ms) line = -1
    else next = Math.min(next, details.end_ms)
  }
  if (line !== -1 && details?.words?.length) {
    const words = details.words
    const index = latest(words, position, item => item.start_ms)
    const item = words[index]
    if (item && position < item.end_ms) {
      word = index
      next = Math.min(next, item.end_ms)
    }
    next = Math.min(next, words[index + 1]?.start_ms ?? Infinity)
  }
  return { line, word, next }
}

export function selectCurrentLine(text: LyricsText | null, position: number, userOffset: number): LyricsLine | null {
  if (!text) return null
  if (text.format === 'plain') return text.lines[0] ?? null
  return text.lines[lyricFrame(lineMarkers(text), {}, position + userOffset - text.offset_ms).line] ?? null
}
