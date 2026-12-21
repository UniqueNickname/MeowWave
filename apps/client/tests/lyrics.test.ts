import type { LyricsLine, LyricsText } from '../src/features/lyrics'
import { invoke, isTauri } from '@tauri-apps/api/core'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { effectScope, ref } from 'vue'
import { clampSeek, selectCurrentLine, useLyricsWorkspace } from '../src/features/lyrics'
import { planLyricsBackfill, readOfflineLyrics, resolveLyrics } from '../src/features/lyrics/model/api'
import { buildLyricsQuery } from '../src/widgets/local-player/model/buildLyricsQuery'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn(), isTauri: vi.fn(() => false) }))

beforeEach(() => {
  vi.mocked(invoke).mockReset()
  vi.mocked(isTauri).mockReturnValue(false)
})

describe('current line selection', () => {
  it('selects the last marker ≤ effective position in LRC', () => {
    const text: LyricsText = {
      format: 'lrc',
      lines: [
        { timestamp_ms: 0, text: 'line1' },
        { timestamp_ms: 30_000, text: 'line2' },
        { timestamp_ms: 60_000, text: 'line3' },
      ],
      offset_ms: 0,
    }
    // Position 45_000 → last marker ≤ 45_000 is line2 (30_000).
    const line = selectCurrentLine(text, 45_000, 0)
    expect(line?.text).toBe('line2')
    expect(line?.timestamp_ms).toBe(30_000)
  })

  it('applies signed user offset to position', () => {
    const text: LyricsText = {
      format: 'lrc',
      lines: [
        { timestamp_ms: 0, text: 'line1' },
        { timestamp_ms: 30_000, text: 'line2' },
      ],
      offset_ms: 0,
    }
    // Position 28_000 + offset 2_000 → effective 30_000 → line2.
    const line = selectCurrentLine(text, 28_000, 2_000)
    expect(line?.text).toBe('line2')
    // Position 28_000 + offset -2_000 → effective 26_000 → line1.
    const negative = selectCurrentLine(text, 28_000, -2_000)
    expect(negative?.text).toBe('line1')
  })

  it('returns the first line for plain text (no timestamps)', () => {
    const text: LyricsText = {
      format: 'plain',
      lines: [{ text: 'verse' }],
      offset_ms: 0,
    }
    const line = selectCurrentLine(text, 0, 0)
    expect(line?.text).toBe('verse')
    expect(line?.timestamp_ms).toBeUndefined()
  })

  it('returns null when text is null', () => {
    const line = selectCurrentLine(null, 0, 0)
    expect(line).toBeNull()
  })

  it('keeps original order for equal timestamps', () => {
    const text: LyricsText = {
      format: 'lrc',
      lines: [
        { timestamp_ms: 30_000, text: 'a' },
        { timestamp_ms: 30_000, text: 'b' },
      ],
      offset_ms: 0,
    }
    // Position 30_000 → last marker ≤ 30_000 is 'b' (original order preserved).
    const line = selectCurrentLine(text, 30_000, 0)
    expect(line?.text).toBe('b')
  })
})

describe('seek clamping', () => {
  it('clamps seek position to duration', () => {
    // Position 60_000 with duration 50_000 → clamped to 50_000.
    expect(clampSeek(60_000, 50_000)).toBe(50_000)
    // Position -10_000 → clamped to 0.
    expect(clampSeek(-10_000, 50_000)).toBe(0)
  })

  it('clamps negative positions even when duration is unknown', () => {
    expect(clampSeek(60_000)).toBe(60_000)
    expect(clampSeek(-10_000)).toBe(0)
  })
})

describe('lyrics workspace', () => {
  it('passes background candidates to the native scheduler without resolving them', async () => {
    vi.mocked(invoke).mockResolvedValue({ deferred_until: [60000], wait_ms: 2500 })
    const plan = await planLyricsBackfill([{ recording_id: 'song', title: 'song', artist: 'artist' }])
    expect(invoke).toHaveBeenCalledWith('lyrics_backfill_plan', {
      candidates: [{ recording_id: 'song', query: { title: 'song', artist: 'artist' } }],
    })
    expect(plan).toEqual({ deferred_until: [60000], wait_ms: 2500 })
  })

  it('resolves lyrics through the native adapter', async () => {
    // isTauri() returns false → browser preview, no native contract.
    const query = { title: 'song', artist: 'artist' }
    const response = await resolveLyrics(query)
    expect(response.text).toBeNull()
    expect(response.error).toBe('LYRICS_PROVIDER_DISABLED')
  })

  it('reads offline cache only when permitted', async () => {
    // isTauri() returns false → no cache available.
    const cached = await readOfflineLyrics('recording1')
    expect(cached).toBeNull()
  })

  it('computes current line from playback position', async () => {
    const query = { title: 'song', artist: 'artist', external_id: 'lrclib123' }
    const position = { position_ms: 45_000, duration_ms: 60_000, user_offset_ms: 0 }
    const playback = ref(position)
    vi.mocked(isTauri).mockReturnValue(true)
    vi.mocked(invoke).mockResolvedValue({ text: { format: 'lrc', offset_ms: 0, lines: [{ timestamp_ms: 30_000, text: 'verse' }, { timestamp_ms: 60_000, text: 'chorus' }] }, error: null, cached: false })
    const workspace = useLyricsWorkspace(query, playback)
    await vi.waitFor(() => expect(workspace.currentLine.value?.text).toBe('verse'))
    expect(workspace.format.value).toBe('lrc')
    playback.value = { ...position, position_ms: 60_000 }
    expect(workspace.currentLine.value?.text).toBe('chorus')
  })

  it('adjusts LRC timing in both directions without changing playback and resets for another track', async () => {
    const query = ref({ title: 'song', artist: 'artist' })
    const position = ref({ position_ms: 950, duration_ms: 5000, user_offset_ms: 0 })
    const scope = effectScope()
    try {
      vi.mocked(isTauri).mockReturnValue(true)
      vi.mocked(invoke).mockResolvedValue({ text: { format: 'lrc', offset_ms: 50, lines: [{ timestamp_ms: 0, text: 'verse' }, { timestamp_ms: 1000, text: 'chorus' }] }, error: null, cached: false })
      const workspace = scope.run(() => useLyricsWorkspace(query, position))!
      await vi.waitFor(() => expect(workspace.text.value).not.toBeNull())
      const chorus = workspace.text.value!.lines[1]!
      expect(workspace.currentLine.value?.text).toBe('verse')
      workspace.adjustTiming(1)
      expect(workspace.timingOffset.value).toBe(100)
      expect(workspace.currentLine.value?.text).toBe('chorus')
      expect(workspace.seekByLine(chorus)).toBe(950)
      workspace.adjustTiming(-1)
      workspace.adjustTiming(-1)
      expect(workspace.timingOffset.value).toBe(-100)
      expect(workspace.currentLine.value?.text).toBe('verse')
      expect(workspace.seekByLine(chorus)).toBe(1150)
      expect(position.value.position_ms).toBe(950)
      workspace.resetTiming()
      expect(workspace.seekByLine(chorus)).toBe(1050)
      workspace.adjustTiming(1)
      query.value = { ...query.value, title: 'another song' }
      expect(workspace.timingOffset.value).toBe(0)
      await Promise.resolve()
    } finally {
      scope.stop()
    }
  })

  it('does not adjust timing for plain lyrics', async () => {
    vi.mocked(isTauri).mockReturnValue(true)
    vi.mocked(invoke).mockResolvedValue({ text: { format: 'plain', offset_ms: 0, lines: [{ text: 'verse' }] }, error: null, cached: false })
    const workspace = useLyricsWorkspace({ title: 'song', artist: 'artist' }, ref({ position_ms: 0, user_offset_ms: 0 }))
    await vi.waitFor(() => expect(workspace.format.value).toBe('plain'))
    workspace.adjustTiming(1)
    expect(workspace.timingOffset.value).toBe(0)
  })

  it('seek by line clamps to duration', () => {
    const query = { title: 'song', artist: 'artist' }
    const position = { position_ms: 0, duration_ms: 50_000, user_offset_ms: 0 }
    const workspace = useLyricsWorkspace(query, ref(position))
    // Seek by a line with timestamp 60_000 → clamped to 50_000.
    const line: LyricsLine = { timestamp_ms: 60_000, text: 'verse' }
    const target = workspace.seekByLine(line)
    expect(target).toBe(50_000)
  })

  it('auto-scroll tracks the current line', async () => {
    const query = { title: 'song', artist: 'artist' }
    const position = { position_ms: 30_000, duration_ms: 60_000, user_offset_ms: 0 }
    vi.mocked(isTauri).mockReturnValue(true)
    vi.mocked(invoke).mockResolvedValue({ text: { format: 'lrc', offset_ms: 0, lines: [{ timestamp_ms: 30_000, text: 'verse' }] }, error: null, cached: false })
    const workspace = useLyricsWorkspace(query, ref(position))
    await vi.waitFor(() => expect(workspace.autoScrollTarget.value).toBe(30_000))
  })

  it('pauses auto-scroll during manual scrolling', () => {
    const query = { title: 'song', artist: 'artist' }
    const position = { position_ms: 30_000, duration_ms: 60_000, user_offset_ms: 0 }
    const workspace = useLyricsWorkspace(query, ref(position))
    // Pause auto-scroll with manual offset 10_000.
    workspace.pauseAutoScroll(10_000)
    expect(workspace.autoScrollPaused.value).toBe(true)
    // The auto-scroll target is held at the manual offset.
    expect(workspace.autoScrollTarget.value).toBe(10_000)
  })

  it('resumes auto-scroll when manual scroll settles', () => {
    const query = { title: 'song', artist: 'artist' }
    const position = { position_ms: 30_000, duration_ms: 60_000, user_offset_ms: 0 }
    const workspace = useLyricsWorkspace(query, ref(position))
    workspace.pauseAutoScroll(10_000)
    workspace.resumeAutoScroll()
    expect(workspace.autoScrollPaused.value).toBe(false)
    // The auto-scroll target resumes tracking the current line.
    expect(workspace.autoScrollTarget.value).toBe(0)
  })
})

it('ignores a late response from a previous track and reloads only when metadata changes', async () => {
  vi.mocked(isTauri).mockReturnValue(true)
  let resolveFirst: (value: unknown) => void = () => {}
  const first = new Promise(resolve => { resolveFirst = resolve })
  const newer = { format: 'lrc', lines: [{ timestamp_ms: 1000, text: 'newer' }], offset_ms: 0 }
  vi.mocked(invoke).mockImplementation(async (_, args) => {
    const { recordingId } = args as { recordingId: string }
    return recordingId === 'first' ? first : { text: newer, error: null, cached: true }
  })
  const query = ref({ recording_id: 'first', title: 'first', artist: 'artist' })
  const position = ref({ position_ms: 0, duration_ms: 60_000, user_offset_ms: 0 })
  const scope = effectScope()
  try {
    const workspace = scope.run(() => useLyricsWorkspace(query, position))!
    query.value = { ...query.value, recording_id: 'second', title: 'second' }
    await vi.waitFor(() => expect(workspace.text.value).toEqual(newer))
    expect(workspace.offlineCached.value).toBe(true)
    resolveFirst({ text: { ...newer, lines: [{ text: 'older' }] }, error: null, cached: false })
    await Promise.resolve()
    position.value.position_ms = 1000
    await vi.waitFor(() => expect(workspace.currentLine.value?.text).toBe('newer'))
    expect(invoke).toHaveBeenCalledTimes(2)
  } finally {
    scope.stop()
  }
})

it('builds a lyrics query for an external track without a catalogue record', async () => {
  const snapshot = { title: 'Song', state: 'playing' as const, position_ms: 0, duration_ms: 180_000, can_seek: true, volume: 1 }
  const query = buildLyricsQuery(snapshot, undefined, { kind: 'external', track: {
    provider: 'youtube', external_id: 'video', title: 'Song', artists: ['Artist'], channel: 'Uploader', duration_ms: 180_000,
  } })
  expect(query).toEqual({ title: 'Song', artist: 'Artist', duration_ms: 180_000 })
  vi.mocked(isTauri).mockReturnValue(true)
  vi.mocked(invoke).mockResolvedValue({ text: null, error: null, cached: false })
  await resolveLyrics(query!)
  expect(invoke).toHaveBeenCalledWith('lyrics_resolve', { recordingId: null, query })
})

it('retains attribution only while the lrc.red text is displayed', async () => {
  vi.mocked(isTauri).mockReturnValue(true)
  const text = { format: 'lrc', lines: [{ timestamp_ms: 0, text: 'fixture' }], offset_ms: 0 }
  vi.mocked(invoke)
    .mockResolvedValueOnce({ text, error: null, cached: false, provider: 'lrc_red' })
    .mockResolvedValueOnce({ text, error: null, cached: true })
  const scope = effectScope()
  const query = ref({ title: 'First', artist: 'Artist' })
  try {
    const workspace = scope.run(() => useLyricsWorkspace(query, ref({ position_ms: 0, user_offset_ms: 0 })))!
    await vi.waitFor(() => expect(workspace.provider.value).toBe('lrc_red'))
    expect(workspace.offlineCached.value).toBe(false)
    query.value = { title: 'Second', artist: 'Artist' }
    await vi.waitFor(() => expect(workspace.offlineCached.value).toBe(true))
    expect(workspace.provider.value).toBeUndefined()
  } finally {
    scope.stop()
  }
})

it('schedules authored word boundaries between snapshots and cancels them on pause or seeking', async () => {
  vi.useFakeTimers({ toFake: ['performance', 'setTimeout', 'clearTimeout'] })
  vi.mocked(isTauri).mockReturnValue(true)
  const text = { format: 'lrc', lines: [{ timestamp_ms: 1000, text: 'A B' }], offset_ms: 100 }
  vi.mocked(invoke).mockResolvedValue({ text, error: null, cached: false, variants: [{
    id: 'fixture', text, source: 'lrclib', sync: 'word', cached: false, presentation: { rows: {
      0: { end_ms: 1500, words: [
        { start_ms: 1000, end_ms: 1100, from: 0, to: 1 },
        { start_ms: 1200, end_ms: 1400, from: 2, to: 3 },
      ] },
    } },
  }] })
  const state = ref({ position_ms: 1100, user_offset_ms: 0, duration_ms: 4000, playing: false })
  const scope = effectScope()
  try {
    const lyrics = scope.run(() => useLyricsWorkspace({ title: 'Synthetic', artist: 'Fixture' }, state))!
    const stop = lyrics.observeTiming()
    await vi.advanceTimersByTimeAsync(0)
    expect(lyrics.activeWord.value).toBe(0)
    state.value.playing = true
    await vi.advanceTimersByTimeAsync(100)
    expect(lyrics.activeWord.value).toBe(-1)
    state.value = { ...state.value, position_ms: 1210, playing: false }
    await vi.advanceTimersByTimeAsync(600)
    expect(lyrics.activeWord.value).toBe(-1)
    state.value.position_ms = 1300
    expect(lyrics.activeWord.value).toBe(1)
    lyrics.adjustTiming(1)
    expect(lyrics.seekByLine(lyrics.text.value!.lines[0]!, 1200)).toBe(1200)
    state.value.position_ms = 1500
    expect(lyrics.currentLine.value).toBeNull()
    stop()
  } finally {
    scope.stop()
    vi.useRealTimers()
  }
})
