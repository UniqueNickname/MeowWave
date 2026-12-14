import type { DiscoveryTrack } from '../../../shared/platform'
import { requestExternalAction } from '../../../shared/platform'
import { rememberDurationCandidates } from '../../../shared/platform/discovery'
import { resolveDiscoveryTrack } from './resolveDiscoveryTrack'
import { queueSourceCheck } from './searchQueue'

export async function submitManualYoutubeDownload(track: DiscoveryTrack, id: string, ignoreDuration = false) {
  await requestExternalAction({
    provider: 'youtube', external_id: id, title: track.title,
    channel: track.artist.name, duration_ms: track.duration_ms,
  }, ignoreDuration ? 'download_youtube_ignore_duration' : 'download_youtube', {
    title: track.title,
    artist: track.artist.name,
    discovery_id: track.id,
    artist_id: track.artist.id,
    album_id: track.album?.id ?? null,
    album: track.album?.title ?? null,
    artwork_url: track.album?.artwork ?? null,
    artist_artwork_url: track.artist.artwork ?? null,
  })
  return `external:youtube:${id}`
}

export async function submitDiscoveryAction(
  track: DiscoveryTrack,
  action: 'like' | 'download',
  current: () => boolean,
  excluded: ReadonlySet<string> = new Set(),
) {
  let source: string | undefined
  let durationMismatch = false
  await resolveDiscoveryTrack(track, async (candidate, traceTrack) => {
    const key = `external:${candidate.provider}:${candidate.external_id}`
    if (excluded.has(key) || await queueSourceCheck(candidate, current, traceTrack) !== true || !current()) return false
    await requestExternalAction(candidate, action, {
      title: track.title,
      artist: track.artist.name,
      discovery_id: track.id,
      artist_id: track.artist.id,
      album_id: track.album?.id ?? null,
      album: track.album?.title ?? null,
      artwork_url: track.album?.artwork ?? null,
      artist_artwork_url: track.artist.artwork ?? null,
    })
    source = key
    return true
  }, current, undefined, undefined, action === 'download' ? async (evidence, candidates) => {
    const count = await rememberDurationCandidates(evidence, candidates).catch(() => 0)
    durationMismatch ||= count > 0
  } : undefined)
  if (current() && !source && durationMismatch) throw new Error('DOWNLOAD_IDENTITY_MISMATCH')
  return current() ? source : undefined
}
