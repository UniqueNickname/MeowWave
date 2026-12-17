import type { PlaybackTrack } from '../../../entities/playback-queue'
import type { AudioAction, AudioSnapshot, PlatformAdapter, PlaybackTransport } from '../../../shared/platform'
import type { PreparePlaybackSource } from './preparePlaybackSource'
import { createPlaybackStop, openPlaybackAudio } from './openPlaybackAudio'
import { preparePlaybackSource } from './preparePlaybackSource'

/** Snapshots carry native track generation and replayable media commands. */
export interface PlaybackEngine {
  available: () => Promise<boolean>
  control: (action: AudioAction) => Promise<AudioSnapshot>
  stop: (mediaFrom?: string) => Promise<AudioSnapshot>
  openRecording: PlaybackTransport['openRecording']
  openManaged: PlaybackTransport['openManaged']
  openTrack: (track: PlaybackTrack, options: Parameters<typeof openPlaybackAudio>[2]) => Promise<AudioSnapshot | null>
  prepare: PreparePlaybackSource
}

// New profile engines share the old owner's final stop barrier on the same adapter.
const stopBarriers = new WeakMap<PlatformAdapter, ReturnType<typeof createPlaybackStop>>()

/** Engine creation is the sole binding point; source policy stays in the existing resolver. */
export function createPlaybackEngine(platform: PlatformAdapter): PlaybackEngine {
  const transport = () => platform.service('playback')
  const control: PlaybackTransport['control'] = async action => (await transport()).control(action)
  let barrier = stopBarriers.get(platform)
  if (!barrier) {
    barrier = createPlaybackStop(control)
    stopBarriers.set(platform, barrier)
  }
  const { stop, settled } = barrier
  async function ready() {
    await settled()
    return transport()
  }
  return {
    available: async () => (await platform.capabilities()).playback,
    control: async action => (await ready()).control(action),
    stop,
    openRecording: async id => (await ready()).openRecording(id),
    openManaged: async (...args) => (await ready()).openManaged(...args),
    openTrack: async (track, options) => openPlaybackAudio(await ready(), track, options),
    prepare: async (...args) => preparePlaybackSource(await ready(), ...args),
  }
}
