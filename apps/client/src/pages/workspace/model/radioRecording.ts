import type { PlaybackTrack } from '../../../entities/playback-queue'
import { publishExternalRecording } from '../../../shared/platform'
import { importDiscoveryRecording } from '../../../shared/platform/discovery'

export function prepareRadioRecording(track: Exclude<PlaybackTrack, { kind: 'catalog' }>): () => Promise<string> {
  if (track.kind === 'discovery') return async () => (await importDiscoveryRecording(track.track.id)).id
  const operation = crypto.randomUUID()
  const source = track.track
  return async () => (await publishExternalRecording({
    title: source.title,
    artists: source.artists?.length ? source.artists : source.channel ? [source.channel] : [],
    duration_ms: source.duration_ms ?? undefined,
    version_kind: 'unknown',
    source: { provider: source.provider, external_key: source.external_id },
  }, operation)).id
}
