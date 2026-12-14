import type { PlaybackTrack } from '../src/entities/playback-queue'
import type { DiscoveryTrack, ExternalTrack } from '../src/shared/platform'
import { describe, expect, it, vi } from 'vitest'
import { effectScope, nextTick, ref } from 'vue'
import { usePlaybackContext } from '../src/entities/playback-queue'
import { sourcePrefetchCandidates, useQueueSourcePrefetch } from '../src/widgets/local-player/model/useQueueSourcePrefetch'

function track(id: string): PlaybackTrack {
  return { kind: 'catalog', recording: { id, title: id, artists: [], version_kind: 'original' } }
}

describe('queue source prefetch', () => {
  it('does not prepare any source with no active playback', async () => {
    const scope = effectScope()
    const prepare = vi.fn(async () => true)
    try {
      const playback = scope.run(() => {
        const playback = usePlaybackContext(() => [])
        useQueueSourcePrefetch(playback, () => ({
          profile: 'one', generation: undefined, downloaded: new Set(), downloads: [],
        }), prepare)
        return playback
      })!
      playback.enqueue(track('queued-only'), false)
      await nextTick()
      expect(prepare).not.toHaveBeenCalled()
    } finally {
      scope.stop()
    }
  })

  it('skips every saved discovery identity, including aliases alongside the primary ID', () => {
    const discovery = (id: string): PlaybackTrack => ({
      kind: 'discovery',
      track: { id, title: 'Song', artist: { id: '1', name: 'Artist', artwork: null },
        album: null, duration_ms: 182000, explicit: false } satisfies DiscoveryTrack,
    })
    const items = ['10', '11', '12', '13'].map(id => ({ id, track: discovery(id) }))
    const result = sourcePrefetchCandidates(items, {
      profile: 'one', generation: 1, downloaded: new Set(), downloads: [{
        recording_id: 'saved', title: 'Song', size_bytes: 4096, duration_ms: 182000,
        discovery_track_id: '10', identity_keys: ['discovery:11', 'discovery:12'],
      }],
    })
    expect(result.map(item => item.id)).toEqual(['13'])
  })

  it('waits for the current source, scans sequentially and skips downloads and duplicate recordings', async () => {
    const scope = effectScope()
    const generation = ref<number>()
    const prepared: string[] = []
    let finish!: () => void
    const pending = new Promise<void>(resolve => { finish = resolve })
    const prepare = vi.fn(async (entry: PlaybackTrack) => {
      if (entry.kind !== 'catalog') return true
      prepared.push(entry.recording.id)
      if (entry.recording.id === 'next') await pending
      return true
    })
    try {
      const playback = scope.run(() => {
        const playback = usePlaybackContext(() => [])
        playback.begin(['first', 'next', 'downloaded', 'next', 'last'].map(track), 0)
        useQueueSourcePrefetch(playback, () => ({
          profile: 'one', generation: generation.value, downloaded: new Set(['downloaded']), downloads: [],
        }), prepare)
        return playback
      })!
      await nextTick()
      expect(prepare).not.toHaveBeenCalled()
      generation.value = 1
      await vi.waitFor(() => expect(prepared).toEqual(['next']))
      expect(prepare).toHaveBeenCalledTimes(1)
      finish()
      await vi.waitFor(() => expect(prepared).toEqual(['next', 'last']))
      playback.enqueue(track('radio-refill'), false)
      await vi.waitFor(() => expect(prepared).toEqual(['next', 'last', 'radio-refill']))
    } finally {
      finish()
      scope.stop()
    }
  })

  it('hands a prepared descriptor to playback only within the same profile and queue', async () => {
    const scope = effectScope()
    const profile = ref('one')
    const source: ExternalTrack = { provider: 'hitmos_fm', external_id: '123', title: 'next', channel: 'Artist', duration_ms: 180000 }
    const prepare = vi.fn(async () => source)
    try {
      const { playback, takePreparedSource } = scope.run(() => {
        const playback = usePlaybackContext(() => [])
        playback.begin(['first', 'next', 'last'].map(track), 0)
        return { playback, ...useQueueSourcePrefetch(playback, () => ({
          profile: profile.value, generation: 1, downloaded: new Set(), downloads: [],
        }), prepare) }
      })!
      await vi.waitFor(() => expect(prepare).toHaveBeenCalledTimes(2))
      expect(takePreparedSource(track('next'))).toEqual(source)
      expect(takePreparedSource(track('next'))).toBeUndefined()
      profile.value = 'two'
      expect(takePreparedSource(track('last'))).toBeUndefined()
      playback.begin(['first', 'last'].map(track), 0)
      expect(takePreparedSource(track('last'))).toBeUndefined()
    } finally {
      scope.stop()
    }
  })

  it('does not scan a fully downloaded queue and ignores the previous generation', async () => {
    const scope = effectScope()
    const generation = ref<number | undefined>(1)
    const downloaded = ref(new Set(['first', 'second']))
    const prepare = vi.fn(async () => true)
    try {
      const playback = scope.run(() => {
        const playback = usePlaybackContext(() => [])
        playback.begin(['first', 'second'].map(track), 0)
        useQueueSourcePrefetch(playback, () => ({
          profile: 'one', generation: generation.value, downloaded: downloaded.value, downloads: [],
        }), prepare)
        return playback
      })!
      await nextTick()
      expect(prepare).not.toHaveBeenCalled()
      generation.value = undefined
      playback.begin(['other', 'last'].map(track), 0)
      await nextTick()
      expect(prepare).not.toHaveBeenCalled()
      generation.value = 2
      await vi.waitFor(() => expect(prepare).toHaveBeenCalledTimes(1))
      expect(prepare).toHaveBeenCalledWith(track('last'), 2, expect.any(Function))
    } finally {
      scope.stop()
    }
  })
})

it('does not continually retry failed speculative searches in the same queue', async () => {
  const scope = effectScope()
  const prepare = vi.fn(async () => false)
  try {
    scope.run(() => {
      const playback = usePlaybackContext(() => [])
      playback.begin(['first', 'next', 'last'].map(track), 0)
      useQueueSourcePrefetch(playback, () => ({
        profile: 'one', generation: 1, downloaded: new Set(), downloads: [],
      }), prepare)
    })
    await vi.waitFor(() => expect(prepare).toHaveBeenCalledTimes(2))
    vi.useFakeTimers()
    await vi.advanceTimersByTimeAsync(120000)
    expect(prepare).toHaveBeenCalledTimes(2)
  } finally {
    vi.useRealTimers()
    scope.stop()
  }
})
