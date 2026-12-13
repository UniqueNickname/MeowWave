import type { DownloadItem } from '../src/shared/platform'
import { invoke } from '@tauri-apps/api/core'
import { expect, it, vi } from 'vitest'
import { createApp, ref } from 'vue'
import { lyricsBackfillActivity, lyricsBackfillWait } from '../src/shared/platform/lyrics-activity'
import { useLyricsBackfill } from '../src/widgets/local-player/model/useLyricsBackfill'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn(), isTauri: () => true }))

it('skips persisted results and waits for provider capacity without flashing an active track', async () => {
  vi.useFakeTimers()
  vi.setSystemTime(new Date('2026-01-01T00:00:00Z'))
  const items = ref<DownloadItem[]>(['cached', 'deferred', 'new'].map(recording_id => ({
    recording_id,
    title: recording_id,
    artist: 'artist',
    size_bytes: 100,
    duration_ms: 180000,
  })))
  const activity: string[] = []
  vi.mocked(invoke).mockImplementation(async (command) => {
    if (command === 'lyrics_backfill_plan') {
      return vi.mocked(invoke).mock.calls.filter(([name]) => name === command).length === 1
        ? { deferred_until: [Number.MAX_SAFE_INTEGER, Date.now() + 60000], wait_ms: 5000 }
        : { deferred_until: [], wait_ms: 0 }
    }
    if (command === 'lyrics_resolve') {
      activity.push(lyricsBackfillActivity.value?.recordingId ?? '')
      return { text: null, error: null, cached: false }
    }
    throw new Error(command)
  })
  const app = createApp({
    setup() {
      useLyricsBackfill(items, ref(false), () => 'profile')
      return () => null
    },
  })
  const root = document.createElement('div')
  app.mount(root)
  try {
    await vi.advanceTimersByTimeAsync(2500)
    expect(lyricsBackfillActivity.value).toBeUndefined()
    expect(activity).toEqual([])
    expect(lyricsBackfillWait.value).toEqual({ profile: 'profile', until: Date.now() + 5000 })
    await vi.advanceTimersByTimeAsync(2500)
    expect(invoke).toHaveBeenCalledTimes(1)
    await vi.advanceTimersByTimeAsync(2500)
    expect(activity).toEqual(['new'])
    expect(lyricsBackfillWait.value).toBeUndefined()
    expect(lyricsBackfillActivity.value).toBeUndefined()
    expect(invoke).toHaveBeenCalledWith('lyrics_resolve', {
      recordingId: 'new',
      query: { title: 'new', artist: 'artist', duration_ms: 180000 },
    })
  } finally {
    app.unmount()
    vi.useRealTimers()
    vi.mocked(invoke).mockReset()
  }
})

it('passes incomplete download metadata to the planner without displaying an active lookup', async () => {
  vi.useFakeTimers()
  const items = ref<DownloadItem[]>([{
    recording_id: 'incomplete', title: 'Song', artist: null, size_bytes: 100, duration_ms: 0,
  }])
  vi.mocked(invoke).mockResolvedValue({ deferred_until: [Date.now() + 60000], wait_ms: 0 })
  const app = createApp({
    setup() {
      useLyricsBackfill(items, ref(false), () => 'profile')
      return () => null
    },
  })
  app.mount(document.createElement('div'))
  try {
    await vi.advanceTimersByTimeAsync(2500)
    expect(invoke).toHaveBeenCalledWith('lyrics_backfill_plan', {
      candidates: [{ recording_id: 'incomplete', query: { title: 'Song', artist: '' } }],
    })
    expect(invoke).toHaveBeenCalledTimes(1)
    expect(lyricsBackfillActivity.value).toBeUndefined()
  } finally {
    app.unmount()
    vi.useRealTimers()
    vi.mocked(invoke).mockReset()
  }
})
