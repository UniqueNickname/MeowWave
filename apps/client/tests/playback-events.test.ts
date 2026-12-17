import type { RepeatMode } from '../src/entities/playback-queue'
import type { AudioSnapshot } from '../src/shared/platform'
import { describe, expect, it, vi } from 'vitest'
import { createPlaybackEvents } from '../src/widgets/local-player/model/playbackEvents'

const playing: AudioSnapshot = { generation: 1, title: 'First', state: 'playing', position_ms: 1000, duration_ms: 5000, can_seek: true, volume: 0.6 }
const ended: AudioSnapshot = { ...playing, state: 'ended', position_ms: 5000 }

function harness() {
  const state = {
    snapshot: playing, native: playing, profile: 'first-profile', generation: 0,
    busy: false, blocked: false, repeat: 'off' as RepeatMode,
  }
  const read = vi.fn(async () => {
    const next = state.native
    // WinRT's Snapshot consumes the command via Transport::take.
    state.native = { ...next, media_command: undefined }
    return next
  })
  const play = vi.fn(async () => {})
  const next = vi.fn(async (_ended: boolean) => {})
  const previous = vi.fn(async () => {})
  const failed = vi.fn()
  const overflow = vi.fn()
  const events = createPlaybackEvents({
    profile: () => state.profile, generation: () => state.generation, snapshot: () => state.snapshot,
    busy: () => state.busy, blocked: () => state.blocked, repeat: () => state.repeat,
    read, publish: snapshot => { state.snapshot = snapshot },
    play, next, previous, failed, overflow,
  })
  events.accept(playing)
  return { state, events, read, play, next, previous, failed, overflow }
}

describe('native playback events', () => {
  it.each(['off', 'all', 'one'] as const)('retains completion until unblocked with repeat %s', async (repeat) => {
    const { state, events, play, next } = harness()
    state.repeat = repeat
    state.blocked = true
    state.native = ended
    await events.poll()
    await events.poll()
    expect(state.snapshot.state).toBe('ended')
    expect(play).not.toHaveBeenCalled()
    expect(next).not.toHaveBeenCalled()

    state.blocked = false
    await events.poll()
    await events.poll()
    if (repeat === 'one') {
      expect(play).toHaveBeenCalledTimes(1)
      expect(next).not.toHaveBeenCalled()
    } else {
      expect(next).toHaveBeenCalledExactlyOnceWith(true, expect.any(Function))
      expect(play).not.toHaveBeenCalled()
    }
  })

  it('handles completion returned by a busy control and re-arms after playback resumes', async () => {
    const { state, events, next } = harness()
    state.busy = true
    state.native = ended
    events.accept(ended)
    await events.poll()
    expect(next).not.toHaveBeenCalled()
    state.busy = false
    await events.poll()
    await events.poll()
    expect(next).toHaveBeenCalledExactlyOnceWith(true, expect.any(Function))
    events.accept(playing)
    state.native = ended
    await events.poll()
    expect(next).toHaveBeenCalledTimes(2)
  })

  it.each(['next', 'previous'] as const)('retains a consumed OS %s command during a blocking dialog', async (command) => {
    const { state, events, next, previous } = harness()
    state.blocked = true
    state.native = { ...playing, media_command: command }
    await events.poll()
    await events.poll()
    expect(next).not.toHaveBeenCalled()
    expect(previous).not.toHaveBeenCalled()
    state.blocked = false
    await events.poll()
    await events.poll()
    if (command === 'next') expect(next).toHaveBeenCalledExactlyOnceWith(false, expect.any(Function))
    else expect(previous).toHaveBeenCalledTimes(1)
  })

  it('does not discard an OS command when a concurrent control supersedes the polling response', async () => {
    const { state, events, read, next } = harness()
    let finish!: (snapshot: AudioSnapshot) => void
    read.mockImplementationOnce(() => new Promise(resolve => { finish = resolve }))
    const poll = events.poll()
    state.generation++
    state.busy = true
    events.accept({ ...playing, volume: 0.8 })
    finish({ ...playing, media_command: 'next' })
    await poll
    expect(state.snapshot.volume).toBe(0.8)
    expect(next).not.toHaveBeenCalled()
    state.busy = false
    await events.poll()
    await events.poll()
    expect(next).toHaveBeenCalledExactlyOnceWith(false, expect.any(Function))
  })

  it('gives an explicit system command priority over the same completion', async () => {
    const { state, events, next, play } = harness()
    state.repeat = 'one'
    state.native = { ...ended, media_command: 'next' }
    await events.poll()
    await events.poll()
    expect(next).toHaveBeenCalledExactlyOnceWith(false, expect.any(Function))
    expect(play).not.toHaveBeenCalled()
  })

  it('drops deferred events when the selected track changes even if the native generation is reused', async () => {
    const { state, events, next, previous } = harness()
    state.blocked = true
    state.native = { ...ended, media_command: 'previous' }
    await events.poll()
    events.reset()
    // Opening another file may reuse the native generation and display title.
    events.accept(playing)
    state.native = playing
    state.blocked = false
    await events.poll()
    expect(previous).not.toHaveBeenCalled()
    expect(next).not.toHaveBeenCalled()
  })

  it('drops a delayed poll from a previous selection', async () => {
    const { state, events, read, next, previous } = harness()
    let finish!: (snapshot: AudioSnapshot) => void
    read.mockImplementationOnce(() => new Promise(resolve => { finish = resolve }))
    const poll = events.poll()
    events.reset()
    const second = { ...playing, title: 'Second', generation: 2 }
    events.accept(second)
    state.native = second
    finish({ ...ended, media_command: 'previous' })
    await poll
    await events.poll()
    expect(state.snapshot.title).toBe('Second')
    expect(previous).not.toHaveBeenCalled()
    expect(next).not.toHaveBeenCalled()
  })

  it('discards events after a native stop during a blocking operation', async () => {
    const { state, events, next, previous } = harness()
    state.blocked = true
    state.native = { ...ended, media_command: 'previous' }
    await events.poll()
    state.native = { ...playing, title: null, generation: 2, state: 'idle' }
    await events.poll()
    state.blocked = false
    await events.poll()
    expect(next).not.toHaveBeenCalled()
    expect(previous).not.toHaveBeenCalled()
  })

  it('ignores a late native response after account switch even when the new session reuses the generation', async () => {
    const { state, events, read, next, previous } = harness()
    let finish!: (snapshot: AudioSnapshot) => void
    read.mockImplementationOnce(() => new Promise(resolve => { finish = resolve }))
    const oldPoll = events.poll()
    state.profile = 'second-profile'
    const second = { ...playing, title: 'Second profile' }
    events.accept(second)
    state.native = second
    finish({ ...ended, media_command: 'previous' })
    await oldPoll
    await events.poll()
    expect(state.snapshot).toEqual(second)
    expect(previous).not.toHaveBeenCalled()
    expect(next).not.toHaveBeenCalled()
  })

  it('never dispatches deferred events into another profile', async () => {
    const { state, events, next, previous } = harness()
    state.blocked = true
    state.native = { ...ended, media_command: 'previous' }
    await events.poll()
    state.profile = 'second-profile'
    state.blocked = false
    await events.poll()
    expect(next).not.toHaveBeenCalled()
    expect(previous).not.toHaveBeenCalled()
  })
})

function batch(base: AudioSnapshot, track_id: string, commands: ('next' | 'previous')[], dropped = 0): AudioSnapshot {
  return { ...base, track_id, media_events: { queue_id: track_id, events: commands.map((command, i) => ({ sequence: i + 1, command })), dropped } }
}

describe('replayable media command batches', () => {
  it('acknowledges accepted commands during blocking, deduplicates replays and retains a mixed series across its own transitions', async () => {
    const { state, events, next, previous, read, play } = harness()
    const commands: string[] = []
    const outgoing = batch(ended, 'first', ['next', 'previous', 'next'])
    events.accept({ ...playing, track_id: 'first' })
    state.repeat = 'one'
    state.blocked = true
    state.native = outgoing
    await events.poll()
    await events.poll()
    expect(read).toHaveBeenLastCalledWith({ queue_id: 'first', through: 3 })
    expect(next).not.toHaveBeenCalled()
    next.mockImplementationOnce(async () => {
      commands.push('next')
      events.reset(true)
      const newTrack = { ...playing, generation: 2, track_id: 'second' }
      events.accept(newTrack)
      state.native = newTrack
    }).mockImplementationOnce(async () => { commands.push('next') })
    previous.mockImplementationOnce(async () => { commands.push('previous') })
    state.blocked = false
    for (let i = 0; i < 4; i++) await events.poll()
    expect(commands).toEqual(['next', 'previous', 'next'])
    expect(play).not.toHaveBeenCalled()
  })

  it('does not acknowledge past the local budget and reports each overflow watermark only once', async () => {
    const { state, events, read, next, overflow } = harness()
    const first = batch(playing, 'first', Array.from<'next'>({ length: 32 }).fill('next'), 2)
    events.accept({ ...playing, track_id: 'first' })
    state.blocked = true
    state.native = first
    await events.poll()
    const additional = { sequence: 33, command: 'previous' as const }
    state.native = { ...first, media_events: { queue_id: 'first', dropped: 2, events: [additional] } }
    await events.poll()
    expect(overflow).toHaveBeenCalledTimes(1)
    expect(next).not.toHaveBeenCalled()
    state.blocked = false
    await events.poll()
    await events.poll()
    await events.poll()
    expect(read).toHaveBeenLastCalledWith({ queue_id: 'first', through: 33 })
    expect(next).toHaveBeenCalledTimes(3)
  })

  it('can replay an unacknowledged batch after an IPC error, but discards a superseded track with the same title and generation', async () => {
    const { state, events, read, next, failed } = harness()
    events.accept({ ...playing, track_id: 'first' })
    const first = batch(playing, 'first', ['next', 'next'])
    state.blocked = true
    state.native = first
    read.mockRejectedValueOnce('AUDIO_UNAVAILABLE')
    await events.poll()
    expect(failed).toHaveBeenCalledWith('AUDIO_UNAVAILABLE')
    await events.poll()
    expect(next).not.toHaveBeenCalled()
    state.native = { ...playing, track_id: 'second' }
    state.blocked = false
    await events.poll()
    expect(next).not.toHaveBeenCalled()
    await events.poll()
    expect(read).toHaveBeenLastCalledWith(undefined)
  })

  it('retains a same-track batch after a concurrent seek without publishing its stale ended state', async () => {
    const { state, events, read, previous, next } = harness()
    const current = { ...playing, track_id: 'first' }
    events.accept(current)
    let finish!: (snapshot: AudioSnapshot) => void
    read.mockImplementationOnce(() => new Promise(resolve => { finish = resolve }))
    const inFlight = events.poll()
    state.generation++
    events.accept({ ...current, position_ms: 800 })
    finish(batch(ended, 'first', ['previous']))
    await inFlight
    expect(state.snapshot.position_ms).toBe(800)
    state.native = { ...current, position_ms: 800 }
    await events.poll()
    expect(previous).toHaveBeenCalledTimes(1)
    expect(next).not.toHaveBeenCalled()
    expect(read).toHaveBeenLastCalledWith({ queue_id: 'first', through: 1 })
  })
})
