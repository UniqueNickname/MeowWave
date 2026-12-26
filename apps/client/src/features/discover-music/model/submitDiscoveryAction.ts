import type { DiscoveryTrack, ExternalTrack } from '../../../shared/platform'
import type { MusicTraceTrack } from '../../../shared/platform/music'
import { requestExternalAction } from '../../../shared/platform'
import { rememberDurationCandidates } from '../../../shared/platform/discovery'
import { queueDiscoveryDownload } from '../../../shared/platform/downloads'
import { readDiscoverySourceOrder, resolveOrderedDiscoveryTrack } from './discoverySourceOrder'
import { resolveDiscoveryTrack } from './resolveDiscoveryTrack'
import { queueSourceCheck } from './searchQueue'

function metadataUnavailable(reason: unknown) {
  const code = reason instanceof Error ? reason.message : reason
  return code === 'EXTERNAL_PROVIDER_UNAVAILABLE' || code === 'EXTERNAL_SOURCE_MISSING'
}

export async function submitManualYoutubeDownload(track: DiscoveryTrack, id: string, ignoreDuration = false) {
  try {
    return await queueDiscoveryDownload(track.id, id, ignoreDuration)
  } catch (reason) {
    if (!metadataUnavailable(reason)) throw reason
  }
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
  if (action === 'download' && current()) {
    try {
      // The materialized recording is sufficient. The Worker resolves and
      // acquires all configured sources without a desktop extractor.
      return await queueDiscoveryDownload(track.id)
    } catch (reason) {
      if (!metadataUnavailable(reason)) throw reason
      if (!current()) return undefined
    }
  }
  let source: string | undefined
  let reviewRequired = false
  async function accept(candidate: ExternalTrack, traceTrack?: MusicTraceTrack) {
    const key = `external:${candidate.provider}:${candidate.external_id}`
    if (excluded.has(key) || await queueSourceCheck(candidate, current, traceTrack, action === 'download' ? action : undefined) !== true || !current()) return false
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
  }
  if (action === 'download') {
    const order = await readDiscoverySourceOrder('download')
    await resolveOrderedDiscoveryTrack(order, track, accept, current, undefined, undefined, async (evidence, candidates) => {
      const count = await rememberDurationCandidates(evidence, candidates).catch(() => 0)
      reviewRequired ||= count > 0
    })
  } else if (track.id.startsWith('bc-t-') || track.id.startsWith('ne-t-') || track.id.startsWith('kh-t-')) {
    await resolveOrderedDiscoveryTrack(await readDiscoverySourceOrder('playback'), track, accept, current)
  } else {
    await resolveDiscoveryTrack(track, accept, current)
  }
  if (current() && !source && reviewRequired) throw new Error('DOWNLOAD_SOURCE_REVIEW_REQUIRED')
  return current() ? source : undefined
}
