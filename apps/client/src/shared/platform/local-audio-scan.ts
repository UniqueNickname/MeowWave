import { invoke } from './invoke'

interface Fingerprint { bytes: number; sha256: string }
export type ScanIssue = 'missing' | 'unreadable' | 'unsafe_path' | 'too_large' | 'unsupported' | 'invalid_audio' | 'missing_tags' | 'duplicate' | 'changed' | 'invalid_sidecar'
type ScanEnd = 'completed' | 'canceled' | 'limit_reached' | 'unavailable'
export interface ScanRow {
  name: string
  file: Fingerprint | null
  modified_ms: number | null
  tags: {
    title: string | null
    album: string | null
    artists: string[]
    album_artists: string[]
    composers: string[]
    disc: number | null
    track: number | null
    duration_ms: number | null
    mbid: string | null
    isrc: string | null
    cover: Fingerprint | null
  } | null
  sidecars: { format: 'lrc' | 'txt'; fingerprint: Fingerprint }[]
  issues: ScanIssue[]
}
export interface ScanPage { kind: 'page'; items: ScanRow[]; offset: number; total: number; end: ScanEnd | null }
type Request = { operation: 'pick'; selection: 'files' | 'folders' }
  | { operation: 'page'; id: string; offset: number }
  | { operation: 'cancel'; id: string }
type Response = ScanPage | { kind: 'started'; id: string } | { kind: 'cancelled' } | { kind: 'stopped' }

export function localAudioScan(request: Request) {
  return invoke<Response>('local_audio_scan', { request })
}
