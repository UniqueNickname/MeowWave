import type { PlaybackTrack } from '../src/entities/playback-queue'
import type { AudioAction, AudioSnapshot } from '../src/shared/platform'
import type { PlaybackEngine } from '../src/widgets/local-player/model/playbackEngine'
import type { PlaybackController } from '../src/widgets/local-player/model/usePlaybackController'
import { describe, expect, it, vi } from 'vitest'
import { createApp, defineComponent, h, nextTick, onScopeDispose, ref } from 'vue'
import { useDownloadInventory } from '../src/features/manage-downloads'
import { isPlaybackBlocked, setPlaybackBlocked } from '../src/shared/ui/playbackBlocking'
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
    openRecording: async () => null, openManaged: async () => null, prepare: async () => false,
  }
  let controller!: PlaybackController
  const failed = vi.fn()
  const host = document.createElement('div')
  const visible = ref(false)
  const detachPresentation = vi.fn()
  const Presentation = defineComponent({
    setup() {
      onScopeDispose(detachPresentation)
      return () => h('output', { id: 'test-presentation' }, controller.snapshot.value?.title ?? '')
    },
  })
  const app = createApp({
    setup() {
      controller = usePlaybackController({
        profile: () => 'controller-test', queueItems: () => [], libraryRevision: () => 0,
        blocked: isPlaybackBlocked, failed,
      }, useDownloadInventory(), engine)
      return () => visible.value ? h(Presentation) : null
    },
  })
  app.mount(host)
  return {
    controller, app, host, stop, control, openTrack, failed, visible, detachPresentation,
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
      await controller.endSession()
      app.unmount()
      vi.useRealTimers()
    }
    expect(stop).toHaveBeenCalledTimes(3)
  })

  it('keeps the profile queue and current track across presentation remounts, but stops on explicit close', async () => {
    const { controller, app, host, stop, visible, detachPresentation } = harness()
    try {
      await controller.start()
      await controller.playContext(tracks, 0)
      const id = controller.activeQueueId.value
      visible.value = true
      await nextTick()
      expect(host.querySelector('#test-presentation')?.textContent).toBe('First')
      visible.value = false
      await nextTick()
      expect(detachPresentation).toHaveBeenCalledOnce()
      expect(stop).toHaveBeenCalledOnce()
      visible.value = true
      await nextTick()
      expect(host.querySelector('#test-presentation')?.textContent).toBe('First')
      expect(controller.activeQueueId.value).toBe(id)
      expect(controller.contextItems.value).toHaveLength(2)
      await Promise.all([controller.endSession(), controller.endSession()])
      expect(stop).toHaveBeenCalledTimes(2)
      expect(await controller.playContext(tracks, 1)).toBeUndefined()
    } finally {
      app.unmount()
    }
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
      await controller.endSession()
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
      await controller.endSession()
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

  it('uses the displayed order for both manual and native-ended transitions', async () => {
    vi.useFakeTimers()
    const random = vi.spyOn(Math, 'random').mockReturnValue(0.2)
    const { controller, app, openTrack, setNative } = harness()
    try {
      await controller.start()
      const album = Array.from({ length: 11 }, (_, index): PlaybackTrack => ({
        kind: 'external', track: { provider: 'soundcloud', external_id: String(index), title: `Song ${index}`, channel: null, duration_ms: 5000 },
      }))
      await controller.playContext(album, 0)
      const active = controller.activeQueueId.value
      controller.toggleShuffle()
      const display = () => controller.displayedContext.value.map(item => item.track.kind === 'external' && item.track.track.title)
      const expected = display()
      expect(expected).not.toEqual(album.map(entry => entry.kind === 'external' && entry.track.title))
      expect(controller.activeQueueId.value).toBe(active)
      expect(openTrack).toHaveBeenCalledTimes(1)
      for (let step = 1; step < expected.length; step++) {
        if (step % 2 === 1) await controller.nextTrack()
        else {
          setNative({ state: 'ended' })
          await vi.advanceTimersByTimeAsync(400)
        }
        expect(controller.snapshot.value?.title).toBe(expected[step])
        expect(display()).toEqual(expected)
      }
      expect(openTrack.mock.calls.map(([entry]) => entry.kind === 'external' && entry.track.title)).toEqual(expected)
      expect(await controller.nextTrack()).toBe(false)
      controller.toggleShuffle()
      expect(display()).toEqual(album.map(entry => entry.kind === 'external' && entry.track.title))
    } finally {
      await controller.endSession()
      app.unmount()
      random.mockRestore()
      vi.useRealTimers()
    }
  })

  it('continues to an available item when a queued track cannot be opened', async () => {
    const random = vi.spyOn(Math, 'random').mockReturnValue(0.9)
    const { controller, app, openTrack } = harness()
    try {
      await controller.start()
      const third: PlaybackTrack = { kind: 'external', track: { provider: 'soundcloud', external_id: '3', title: 'Third', channel: null, duration_ms: 5000 } }
      await controller.playContext([...tracks, third], 0)
      controller.toggleShuffle()
      openTrack.mockResolvedValueOnce(null)
      expect(await controller.nextTrack()).toBe(true)
      expect(controller.snapshot.value?.title).toBe('Third')
      expect(controller.displayedContext.value.map(item => item.track.kind === 'external' && item.track.track.title)).toEqual(['First', 'Third'])
    } finally {
      await controller.endSession()
      app.unmount()
      random.mockRestore()
    }
  })
})
