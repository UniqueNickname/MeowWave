import type { PlaybackTrack } from '../src/entities/playback-queue'
import type { AudioAction, AudioSnapshot } from '../src/shared/platform'
import type { PlaybackEngine } from '../src/widgets/local-player/model/playbackEngine'
import type { PlaybackController } from '../src/widgets/local-player/model/usePlaybackController'
import { describe, expect, it, vi } from 'vitest'
import { createApp } from 'vue'
import { isPlaybackBlocked, setPlaybackBlocked } from '../src/shared/ui/playbackBlocking'
import { useDownloadInventory } from '../src/widgets/local-player/model/useDownloadInventory'
import { usePlaybackController } from '../src/widgets/local-player/model/usePlaybackController'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn(async () => null), isTauri: () => true }))

const tracks: PlaybackTrack[] = ['First', 'Second'].map((title, index) => ({
  kind: 'external', track: { provider: 'soundcloud', external_id: String(index), title, channel: null, duration_ms: 5000 },
}))
const idle: AudioSnapshot = { generation: 0, title: null, state: 'idle', position_ms: 0, duration_ms: null, can_seek: false, volume: 0.6 }

function harness() {
  let native = idle
  let generation = 0
  let handedOff: AudioSnapshot['media_events']
  let lateInput: (() => void) | undefined
  const stop = vi.fn(async (mediaFrom?: string) => {
    if (mediaFrom && mediaFrom === native.track_id) lateInput?.()
    handedOff = mediaFrom && mediaFrom === native.track_id ? native.media_events : undefined
    native = { ...idle, generation: ++generation }
    return native
  })
  const control = vi.fn(async (action: AudioAction) => {
    if (action.kind === 'play') native = { ...native, state: 'playing', position_ms: 0 }
    if (action.kind === 'pause') native = { ...native, state: 'paused' }
    if (action.kind === 'seek') native = { ...native, position_ms: action.position_ms }
    if (action.kind !== 'snapshot') return native
    const ack = action.media_ack
    const batch = native.media_events
    if (ack && batch?.queue_id === ack.queue_id) {
      native = { ...native, media_events: { ...batch, events: batch.events.filter(event => event.sequence > ack.through) } }
    }
    const result = native
    native = { ...native, media_command: undefined }
    return result
  })
  const openTrack = vi.fn<PlaybackEngine['openTrack']>(async (entry, options) => {
    if (entry.kind !== 'external') return null
    native = { ...idle, generation: options.generation, title: entry.track.title, track_id: `track-${options.generation}`, state: 'playing', duration_ms: 5000, can_seek: true, media_events: handedOff }
    return native
  })
  const engine: PlaybackEngine = {
    available: async () => true, control, stop, openTrack,
    openRecording: async () => null, openManaged: async () => null,
  }
  let controller!: PlaybackController
  const failed = vi.fn()
  const host = document.createElement('div')
  const app = createApp({
    setup() {
      controller = usePlaybackController({
        profile: () => 'controller-test', queueItems: () => [], libraryRevision: () => 0,
        blocked: isPlaybackBlocked, failed,
      }, useDownloadInventory(), engine)
      return () => null
    },
  })
  app.mount(host)
  return {
    controller, app, host, stop, control, openTrack, failed,
    setNative: (changes: Partial<AudioSnapshot>) => { native = { ...native, ...changes } },
    lateInput: (append: () => void) => {
      lateInput = () => {
        lateInput = undefined
        append()
      }
    },
  }
}

describe('profile playback controller without a player component', () => {
  it('advances the same queue after explicit blocking, consumes OS next once, and supports transport controls', async () => {
    vi.useFakeTimers()
    const { controller, app, host, openTrack, stop, setNative, failed } = harness()
    const first = Symbol('first-blocker')
    const second = Symbol('second-blocker')
    try {
      await controller.start()
      expect(host.querySelector('#local-player')).toBeNull()
      await controller.playContext(tracks, 0)
      expect(controller.snapshot.value?.title).toBe('First')
      await controller.apply({ kind: 'pause' })
      expect(controller.playing.value).toBe(false)
      await controller.apply({ kind: 'seek', position_ms: 900 })
      expect(controller.snapshot.value?.position_ms).toBe(900)
      await controller.apply({ kind: 'play' })
      expect(controller.playing.value).toBe(true)
      setPlaybackBlocked(first, true)
      setPlaybackBlocked(second, true)
      setNative({ state: 'ended', media_command: 'next' })
      await vi.advanceTimersByTimeAsync(800)
      expect(openTrack).toHaveBeenCalledTimes(1)
      setPlaybackBlocked(first, false)
      await vi.advanceTimersByTimeAsync(400)
      expect(openTrack).toHaveBeenCalledTimes(1)
      setPlaybackBlocked(second, false)
      await vi.advanceTimersByTimeAsync(800)
      expect(controller.snapshot.value?.title).toBe('Second')
      expect(openTrack).toHaveBeenCalledTimes(2)
      expect(controller.contextItems.value).toHaveLength(2)
      expect(failed).not.toHaveBeenCalled()
    } finally {
      setPlaybackBlocked(first, false)
      setPlaybackBlocked(second, false)
      app.unmount()
      vi.useRealTimers()
    }
    expect(stop).toHaveBeenCalledTimes(3)
  })

  it('carries a mixed native batch across queue advances without a second ended advance', async () => {
    vi.useFakeTimers()
    const { controller, app, openTrack, stop, setNative, lateInput, failed } = harness()
    const blocker = Symbol('batch-blocker')
    try {
      await controller.start()
      await controller.playContext(tracks, 0)
      setPlaybackBlocked(blocker, true)
      setNative({
        state: 'ended',
        media_events: { queue_id: 'queue-first', dropped: 0, events: [{ sequence: 1, command: 'next' }] },
      })
      lateInput(() => setNative({
        media_events: { queue_id: 'queue-first', dropped: 0, events: [
          { sequence: 2, command: 'previous' },
          { sequence: 3, command: 'next' },
        ] },
      }))
      await vi.advanceTimersByTimeAsync(1200)
      expect(openTrack).toHaveBeenCalledTimes(1)
      setPlaybackBlocked(blocker, false)
      await vi.advanceTimersByTimeAsync(2000)
      expect(openTrack.mock.calls.map(([entry]) => entry.kind === 'external' && entry.track.title))
        .toEqual(['First', 'Second', 'First', 'Second'])
      expect(controller.snapshot.value?.title).toBe('Second')
      expect(stop.mock.calls.slice(1).map(([from]) => from)).toEqual(['track-1', 'track-2', 'track-3'])
      expect(failed).not.toHaveBeenCalled()
    } finally {
      setPlaybackBlocked(blocker, false)
      app.unmount()
      vi.useRealTimers()
    }
  })

  it('ignores stale open results after a newer transition and after profile disposal', async () => {
    const { controller, app, openTrack, stop } = harness()
    let finish!: (snapshot: AudioSnapshot) => void
    let entered!: () => void
    const started = new Promise<void>(resolve => { entered = resolve })
    openTrack.mockImplementationOnce(async () => {
      entered()
      return new Promise<AudioSnapshot>(resolve => { finish = resolve })
    })
    let unmounted = false
    try {
      await controller.start()
      const first = controller.playContext(tracks, 0)
      await started
      await controller.toggleContextItem(controller.contextItems.value[1]!)
      expect(controller.snapshot.value?.title).toBe('Second')
      finish({ ...idle, title: 'First', state: 'playing' })
      expect(await first).toBe(false)
      expect(controller.snapshot.value?.title).toBe('Second')
      let finishAfterDispose!: (snapshot: AudioSnapshot) => void
      let enterAfterDispose!: () => void
      const opening = new Promise<void>(resolve => { enterAfterDispose = resolve })
      openTrack.mockImplementationOnce(async () => {
        enterAfterDispose()
        return new Promise<AudioSnapshot>(resolve => { finishAfterDispose = resolve })
      })
      const pending = controller.playContext(tracks, 0)
      await opening
      const before = controller.snapshot.value
      app.unmount()
      unmounted = true
      finishAfterDispose({ ...idle, title: 'Stale', state: 'playing' })
      expect(await pending).toBe(false)
      expect(controller.snapshot.value).toBe(before)
      expect(stop).toHaveBeenCalledTimes(4)
    } finally {
      if (!unmounted) app.unmount()
    }
  })
})
