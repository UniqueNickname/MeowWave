import type { AudioSnapshot } from '../src/shared/platform'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { effectScope, ref } from 'vue'
import { usePlayerVolume } from '../src/widgets/local-player/model/usePlayerVolume'

function snapshot(volume: number): AudioSnapshot {
  return { title: 'Song', state: 'playing', position_ms: 100, duration_ms: 5000, can_seek: true, volume }
}

function deferred<T>() {
  let resolve!: (value: T) => void
  let reject!: (reason: unknown) => void
  const promise = new Promise<T>((yes, no) => { resolve = yes; reject = no })
  return { promise, resolve, reject }
}

function harness() {
  const owner = ref('first')
  const scope = effectScope()
  const values: number[] = []
  const writes: ReturnType<typeof deferred<AudioSnapshot>>[] = []
  const failed = vi.fn()
  const volume = scope.run(() => usePlayerVolume({
    profile: () => owner.value,
    write: (value) => {
      values.push(value)
      const request = deferred<AudioSnapshot>()
      writes.push(request)
      return request.promise
    },
    failed,
  }))!
  return { owner, scope, values, writes, volume, failed }
}

afterEach(() => { vi.useRealTimers() })

describe('volume intent alongside independent playback snapshots', () => {
  it('keeps both bounds immediate and sends just first and final values during a fast drag', async () => {
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout', 'performance'] })
    const { scope, volume, values, writes } = harness()
    try {
      await volume.sample(async () => snapshot(0.65))
      const oldPoll = deferred<AudioSnapshot>()
      const polled = volume.sample(() => oldPoll.promise)
      volume.set(0)
      expect(volume.value.value).toBe(0)
      for (let step = 1; step <= 100; step++) volume.set(step / 100)
      volume.flush()
      expect(volume.value.value).toBe(1)
      expect(values).toEqual([0])
      const beforeAck = deferred<AudioSnapshot>()
      const competing = volume.sample(() => beforeAck.promise)
      writes[0].resolve(snapshot(0))
      await Promise.resolve()
      expect(values).toEqual([0, 1])
      expect(volume.value.value).toBe(1)
      writes[1].resolve(snapshot(1))
      await Promise.resolve()
      oldPoll.resolve(snapshot(0.65))
      beforeAck.resolve(snapshot(0))
      await Promise.all([polled, competing])
      expect(volume.value.value).toBe(1)
      await volume.sample(async () => snapshot(0.7))
      expect(volume.value.value).toBe(0.7)
    } finally { scope.stop() }
  })

  it('coalesces a responsive transport and resumes authoritative state after a failed final write', async () => {
    vi.useFakeTimers({ toFake: ['setTimeout', 'clearTimeout', 'performance'] })
    const { scope, volume, values, writes, failed } = harness()
    try {
      volume.set(0.2)
      writes[0].resolve(snapshot(0.2))
      await Promise.resolve()
      volume.set(0.3)
      volume.set(0.4)
      expect(volume.value.value).toBe(0.4)
      await vi.advanceTimersByTimeAsync(31)
      expect(values).toEqual([0.2])
      await vi.advanceTimersByTimeAsync(1)
      expect(values).toEqual([0.2, 0.4])
      writes[1].reject('AUDIO_PLAYBACK_FAILED')
      await Promise.resolve()
      expect(failed).toHaveBeenCalledExactlyOnceWith('AUDIO_PLAYBACK_FAILED')
      expect(volume.value.value).toBe(0.2)
      await volume.sample(async () => snapshot(0.5))
      expect(volume.value.value).toBe(0.5)
    } finally { scope.stop() }
  })

  it('drops queued writes on profile change and samples the new owner without old replies', async () => {
    const { owner, scope, volume, values, writes, failed } = harness()
    try {
      volume.set(0.2)
      volume.set(0.4)
      owner.value = 'second'
      await volume.sample(async () => snapshot(0.6))
      writes[0].resolve(snapshot(0.2))
      await Promise.resolve()
      expect(values).toEqual([0.2])
      expect(volume.value.value).toBe(0.6)
      volume.set(0.8)
      scope.stop()
      writes[1].reject('AUDIO_PLAYBACK_FAILED')
      await Promise.resolve()
      expect(failed).not.toHaveBeenCalled()
    } finally { scope.stop() }
  })
})
