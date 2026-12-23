import { invoke } from './invoke'

export interface AndroidLyrics { format: 'plain' | 'lrc', text: string, plain?: string | null, offset_ms: number, cached: boolean }
export const androidLyrics = {
  read: (recordingId: string, localOnly = false) => invoke<{ result: AndroidLyrics | null }>('android_lyrics_control', { command: { action: 'read', recording_id: recordingId, local_only: localOnly } }),
  offset: (recordingId: string, offset: number) => invoke<{ result: { offset_ms: number } }>('android_lyrics_control', { command: { action: 'offset', recording_id: recordingId, offset_ms: offset } }),
}
