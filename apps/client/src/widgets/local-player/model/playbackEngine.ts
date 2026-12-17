import type { AudioAction, AudioSnapshot, PlatformAdapter } from '../../../shared/platform'
import { createPlatformAdapter, openManagedAudio } from '../../../shared/platform'
import { createPlaybackStop, openPlaybackAudio } from './openPlaybackAudio'

/** Native transport contract: snapshots include track generation, state and replayable media commands. */
export interface PlaybackEngine {
  available: () => Promise<boolean>
  control: (action: AudioAction) => Promise<AudioSnapshot>
  stop: (mediaFrom?: string) => Promise<AudioSnapshot>
  openRecording: (recordingId?: string) => Promise<AudioSnapshot | null>
  openManaged: typeof openManagedAudio
  openTrack: typeof openPlaybackAudio
}

export function createPlaybackEngine(platform: PlatformAdapter = createPlatformAdapter()): PlaybackEngine {
  return {
    available: async () => (await platform.capabilities()).playback,
    control: async action => (await platform.service('playback')).control(action),
    stop: createPlaybackStop(),
    openRecording: async id => (await platform.service('playback')).openRecording(id),
    openManaged: openManagedAudio,
    openTrack: openPlaybackAudio,
  }
}
