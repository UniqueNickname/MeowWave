import type { AudioAction, AudioSnapshot } from '../../../shared/platform'
import { controlAudio, getNativeRuntime, openAudioFile, openManagedAudio } from '../../../shared/platform'
import { createPlaybackStop, openPlaybackAudio } from './openPlaybackAudio'

/** Native transport contract: snapshots include track generation, state and consumed media commands. */
export interface PlaybackEngine {
  available: () => Promise<boolean>
  control: (action: AudioAction) => Promise<AudioSnapshot>
  stop: () => Promise<AudioSnapshot>
  openRecording: typeof openAudioFile
  openManaged: typeof openManagedAudio
  openTrack: typeof openPlaybackAudio
}

export function createPlaybackEngine(): PlaybackEngine {
  return {
    available: async () => (await getNativeRuntime())?.platform === 'windows',
    control: controlAudio,
    stop: createPlaybackStop(),
    openRecording: openAudioFile,
    openManaged: openManagedAudio,
    openTrack: openPlaybackAudio,
  }
}
