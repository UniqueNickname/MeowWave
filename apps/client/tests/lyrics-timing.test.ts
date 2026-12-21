import { describe, expect, it } from 'vitest'
import { lineMarkers, lyricFrame } from '../src/features/lyrics/model/timing'

describe('lyrics cue selection', () => {
  it('uses exclusive real ends and does not stretch words through gaps', () => {
    const markers = [{ at: 1000, index: 0 }, { at: 3000, index: 1 }]
    const rows = { 0: { end_ms: 2500, words: [
      { start_ms: 1200, end_ms: 1400, from: 0, to: 1 },
      { start_ms: 1800, end_ms: 2000, from: 2, to: 3 },
    ] } }
    expect(lyricFrame(markers, rows, 999)).toEqual({ line: -1, word: -1, next: 1000 })
    expect(lyricFrame(markers, rows, 1200)).toEqual({ line: 0, word: 0, next: 1400 })
    expect(lyricFrame(markers, rows, 1400)).toEqual({ line: 0, word: -1, next: 1800 })
    expect(lyricFrame(markers, rows, 1900)).toEqual({ line: 0, word: 1, next: 2000 })
    expect(lyricFrame(markers, rows, 2500)).toEqual({ line: -1, word: -1, next: 3000 })
    expect(lyricFrame(markers, rows, 4999).line).toBe(1)
  })

  it('keeps the last tied line and searches a 4096-line text by index', () => {
    const markers = lineMarkers({
      format: 'lrc', offset_ms: 0,
      lines: Array.from({ length: 4096 }, (_, i) => ({ text: String(i), timestamp_ms: Math.floor(i / 2) * 1000 })),
    })
    expect(lyricFrame(markers, {}, 2_047_100).line).toBe(4095)
    expect(lyricFrame(markers, {}, 1_024_010).line).toBe(2049)
    expect(lyricFrame(markers, {}, 100).line).toBe(1)
  })
})
