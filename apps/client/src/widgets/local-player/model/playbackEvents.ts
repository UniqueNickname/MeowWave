import type { RepeatMode } from '../../../entities/playback-queue'
import type { AudioSnapshot } from '../../../shared/platform'

type MediaCommand = NonNullable<AudioSnapshot['media_command']>

interface Options {
  profile: () => string
  generation: () => number
  snapshot: () => AudioSnapshot | undefined
  busy: () => boolean
  blocked: () => boolean
  read: () => Promise<AudioSnapshot>
  publish: (snapshot: AudioSnapshot) => void
  repeat: () => RepeatMode
  play: () => Promise<unknown>
  next: (ended: boolean) => Promise<unknown>
  previous: () => Promise<unknown> | undefined
  failed: (reason: unknown) => void
}

/** Retain native events until the current selection can handle them. */
export function createPlaybackEvents(options: Options) {
  const profile = options.profile()
  let selection = 0
  let polling = false
  let dispatching: number | undefined
  let observed: AudioSnapshot | undefined
  let ended = false
  let pendingEnd = false
  const commands: MediaCommand[] = []

  function reset() {
    selection++
    dispatching = undefined
    observed = undefined
    ended = false
    pendingEnd = false
    commands.length = 0
  }

  function accept(next: AudioSnapshot) {
    if (!next.title || next.error || next.state === 'error'
      || (observed && (observed.generation !== next.generation || observed.title !== next.title))) reset()
    if (next.title && !next.error && next.state !== 'error') {
      observed = next
      if (next.media_command) commands.push(next.media_command)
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
    dispatching = token
    try {
      if (event === 'previous') await options.previous()
      else if (event === 'ended' && options.repeat() === 'one') await options.play()
      else await options.next(event === 'ended')
    } catch (reason) {
      if (token === selection && options.profile() === profile) options.failed(reason)
    } finally {
      if (dispatching === token) dispatching = undefined
    }
  }

  async function poll() {
    const before = options.snapshot()
    if (options.profile() !== profile || options.busy() || polling || !before?.title || before.state === 'error') return
    const token = selection
    const request = options.generation()
    const current = () => token === selection && options.profile() === profile
    polling = true
    try {
      const next = await options.read()
      if (!current()) return
      if (request !== options.generation()) {
        // Snapshot reads consume SMTC commands. A concurrent volume/pause/seek
        // invalidates the position/state response, not a command for this track.
        const latest = options.snapshot()
        if (next.media_command && next.title === before.title && latest && latest.title === before.title
          && next.generation === before.generation && latest.generation === before.generation) commands.push(next.media_command)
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
