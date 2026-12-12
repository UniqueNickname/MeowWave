import { invoke } from '@tauri-apps/api/core'

export type AudioAction =
  | { kind: 'snapshot' | 'play' | 'pause' | 'stop' }
  | { kind: 'seek'; position_ms: number }
  | { kind: 'volume'; value: number }

export interface AudioSnapshot {
  generation?: number
  title: string | null
  state: 'idle' | 'loading' | 'playing' | 'paused' | 'ended' | 'error'
  position_ms: number
  duration_ms: number | null
  can_seek: boolean
  volume: number
  error?: string | null
}

export function openAudioFile(recordingId?: string): Promise<AudioSnapshot | null> {
  return invoke('audio_open', recordingId ? { recordingId } : undefined)
}

export function controlAudio(action: AudioAction): Promise<AudioSnapshot> {
  return invoke('audio_control', { action })
}
