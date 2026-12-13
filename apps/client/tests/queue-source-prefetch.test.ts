import type { PlaybackTrack } from '../src/entities/playback-queue'
import { describe, expect, it, vi } from 'vitest'
import { effectScope, nextTick, ref } from 'vue'
import { usePlaybackContext } from '../src/entities/playback-queue'
import { useQueueSourcePrefetch } from '../src/widgets/local-player/model/useQueueSourcePrefetch'

function track(id: string): PlaybackTrack {
  return { kind: 'catalog', recording: { id, title: id, artists: [], version_kind: 'original' } }
}

describe('queue source prefetch', () => {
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
