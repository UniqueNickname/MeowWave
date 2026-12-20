import type { DiscoveryTrack, PlaybackSources, SourceAction, SourceSkipReason } from '../../../shared/platform'
import type { MusicProvider, MusicTraceTrack } from '../../../shared/platform/music'
import { nativePlaybackSources } from '../../../shared/platform'

interface Source { provider: MusicProvider; external_id: string }
const errorCodePattern = /^[A-Z0-9_]{1,64}$/
type TraceEvent =
  | { stage: 'started' }
  | { stage: 'provider_search_skipped'; provider: MusicProvider; operation: SourceAction; reason: SourceSkipReason }
  | { stage: 'hint'; found: boolean }
  | ({ stage: 'candidate_attempt' | 'duplicate_candidate' } & Source)
  | ({ stage: 'candidate_outcome'; accepted: boolean; error_code?: string } & Source)
  | { stage: 'aliases'; count: number }
  | { stage: 'album_reference_unavailable' }
  | { stage: 'album_alignment'; matched: boolean; reference_count: number; candidate_count: number }
  | { stage: 'finished'; accepted: boolean; canceled: boolean }

export interface MusicSearchTrace {
  track: MusicTraceTrack
  report: (event: TraceEvent) => Promise<void>
}

export async function createMusicSearchTrace(track: DiscoveryTrack, sources: PlaybackSources = nativePlaybackSources): Promise<MusicSearchTrace | undefined> {
  const setting = await sources.readTracePreference().catch(() => undefined)
  if (setting?.enabled !== true) return
  const target: MusicTraceTrack = { title: track.title, artist: track.artist.name, duration_ms: track.duration_ms }
  return {
    track: target,
    async report(event) {
      // Diagnostics must never turn a valid source into a failed download.
      await sources.writeTrace(target, event).catch(() => {})
    },
  }
}

export function traceErrorCode(error: unknown): string {
  const code = error instanceof Error ? error.message : error
  return typeof code === 'string' && errorCodePattern.test(code) ? code : 'CANDIDATE_ACTION_FAILED'
}
