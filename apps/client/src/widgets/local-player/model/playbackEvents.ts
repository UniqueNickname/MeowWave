import type { RepeatMode } from '../../../entities/playback-queue'
import type { AudioSnapshot } from '../../../shared/platform'
import type { MediaAck } from '../../../shared/platform/audio'

type MediaCommand = NonNullable<AudioSnapshot['media_command']>

interface Options {
  profile: () => string
  generation: () => number
  snapshot: () => AudioSnapshot | undefined
  busy: () => boolean
  blocked: () => boolean
  read: (ack?: MediaAck) => Promise<AudioSnapshot>
  publish: (snapshot: AudioSnapshot) => void
  repeat: () => RepeatMode
  play: () => Promise<unknown>
  next: (ended: boolean, current?: () => boolean) => Promise<unknown>
  previous: (current?: () => boolean) => Promise<unknown> | undefined
  failed: (reason: unknown) => void
  overflow?: () => void
}

const CAPACITY = 32

function sameTrack(a: AudioSnapshot, b: AudioSnapshot) {
  return a.generation === b.generation && (a.track_id || b.track_id
    ? Boolean(a.track_id && a.track_id === b.track_id)
    : a.title === b.title)
}

/** One bounded FIFO per active profile. Native snapshots are replayable until acknowledged. */
export function createPlaybackEvents(options: Options) {
  const profile = options.profile()
  let selection = 0
  let polling = false
  let dispatching: number | undefined
  let observed: AudioSnapshot | undefined
  let ack: MediaAck | undefined
  let dropped = 0
  let queue: string | undefined
  let ended = false
  let pendingEnd = false
  const commands: MediaCommand[] = []

  function reset(carry = false) {
    if (!carry) {
      selection++
      dispatching = undefined
      commands.length = 0
      ack = undefined
      dropped = 0
      queue = undefined
    }
    observed = undefined
    ended = false
    pendingEnd = false
  }

  function ingest(next: AudioSnapshot) {
    if (next.track_id && next.media_events) {
      const id = next.media_events.queue_id
      if (queue !== id) {
        queue = id
        ack = undefined
        dropped = 0
      }
      const through = ack?.through ?? 0
      let accepted = through
      for (const event of next.media_events.events) {
        if (event.sequence <= accepted) continue
        if (commands.length === CAPACITY) break
        commands.push(event.command)
        accepted = event.sequence
      }
      if (accepted > through) ack = { queue_id: id, through: accepted }
      if (next.media_events.dropped > dropped) {
        dropped = next.media_events.dropped
        options.overflow?.()
      }
    } else if (next.media_command) {
      if (commands.length < CAPACITY) commands.push(next.media_command)
      else options.overflow?.()
    }
  }

  function accept(next: AudioSnapshot, carryOnFailure = false) {
    if (!next.title || next.error || next.state === 'error') reset(carryOnFailure)
    else if (observed && !sameTrack(observed, next)) reset()
    if (next.title && !next.error && next.state !== 'error') {
      // A loading placeholder is not the new native track. Native navigation
      // carries only events already accepted by this controller.
      observed = next.state === 'loading' && !next.track_id && next.generation === undefined ? undefined : next
      ingest(next)
      if (next.state === 'ended') {
        if (!ended) pendingEnd = true
        ended = true
      } else {
        ended = false
        pendingEnd = false
      }
    }
    options.publish(next)
  }

  async function dispatch() {
    if (options.profile() !== profile || options.busy() || options.blocked() || dispatching !== undefined) return
    const event = commands.shift() ?? (pendingEnd ? 'ended' : undefined)
    if (!event) return
    // An explicit system command wins over a simultaneous completion.
    pendingEnd = false
    const token = selection
    const current = () => token === selection && options.profile() === profile
    dispatching = token
    try {
      if (event === 'previous') await options.previous(current)
      else if (event === 'ended' && options.repeat() === 'one') await options.play()
      else if (event === 'next') await options.next(false, current)
      else await options.next(true, current)
    } catch (reason) {
      if (current()) options.failed(reason)
    } finally {
      if (dispatching === token) {
        dispatching = undefined
        if (current() && options.snapshot()?.state === 'error') reset()
      }
    }
  }

  async function poll() {
    const before = options.snapshot()
    if (options.profile() !== profile || options.busy() || polling || dispatching !== undefined || !before?.title || before.state === 'error') return
    const token = selection
    const request = options.generation()
    const current = () => token === selection && options.profile() === profile
    polling = true
    try {
      const next = await options.read(ack)
      if (!current()) return
      if (request !== options.generation()) {
        // Volume/pause/seek invalidate sampled state, not events from the same track.
        const latest = options.snapshot()
        if (latest && sameTrack(next, before) && sameTrack(latest, before) && !next.error && next.state !== 'error') ingest(next)
        return
      }
      accept(next)
    } catch (reason) {
      if (current() && request === options.generation()) options.failed(reason)
      return
    } finally {
      polling = false
    }
    await dispatch()
  }

  return { accept, poll, reset }
}
