import { listen } from '@tauri-apps/api/event'
import { invoke } from './invoke'

export interface CollectionListeningContext {
  kind: 'album' | 'artist' | 'liked' | 'playlist' | 'radio' | 'wave' | 'mix' | 'weekly' | 'thematic' | 'acoustic' | 'discovery' | 'forgotten'
  id: string
}

const canonicalId = /^[\da-f]{8}-(?:[\da-f]{4}-){3}[\da-f]{12}$/i

export function collectionListeningContext(kind: CollectionListeningContext['kind'], id?: string): CollectionListeningContext | undefined {
  return id && canonicalId.test(id) ? { kind, id } : undefined
}

export type AudioAction =
  | { kind: 'snapshot'; media_ack?: MediaAck }
  | { kind: 'stop'; media_from?: string }
  | { kind: 'play' | 'pause' }
  | { kind: 'seek'; position_ms: number }
  | { kind: 'volume'; value: number }
  | { kind: 'metadata'; generation: number; title: string; artist: string; album: string }

export interface MediaAck {
  queue_id: string
  through: number
}

type MediaCommand = 'next' | 'previous'

export interface AudioSnapshot {
  generation?: number
  title: string | null
  state: 'idle' | 'loading' | 'playing' | 'paused' | 'ended' | 'error'
  position_ms: number
  duration_ms: number | null
  can_seek: boolean
  volume: number
  error?: string | null
  track_id?: string
  media_events?: { queue_id: string; events: { sequence: number; command: MediaCommand }[]; dropped: number }
  /** Older bundled/native bridge and test fixtures. */
  media_command?: MediaCommand
}

export function openAudioFile(recordingId?: string): Promise<AudioSnapshot | null> {
  return invoke('audio_open', recordingId ? { recordingId } : undefined)
}

export function controlAudio(action: AudioAction): Promise<AudioSnapshot> {
  return invoke('audio_control', { action })
}

// Native catalog playback can switch between source resolution and opening
// several times; generation makes delayed events from previous tracks harmless.
export type AudioResolutionPhase = 'searching' | 'opening'

export function observeAudioResolution(onPhase: (generation: number, phase: AudioResolutionPhase) => void): Promise<() => void> {
  return listen<{ generation: number; phase: AudioResolutionPhase }>('meowwave-audio-resolution', ({ payload }) => {
    onPhase(payload.generation, payload.phase)
  })
}
