import type { DiscoveryTrack, ExternalTrack, SourcePolicyId } from '../../../shared/platform'
import type { MusicTraceTrack } from '../../../shared/platform/music'
import { readMusicSources, requestExternalAction } from '../../../shared/platform'
import { rememberDurationCandidates } from '../../../shared/platform/discovery'
import { discoveryProviders, resolveDiscoveryTrack } from './resolveDiscoveryTrack'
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
  const preference = action === 'download' ? await readMusicSources() : undefined
  if (!current()) return undefined
  let source: string | undefined
  let reviewRequired = false
  let authenticationRequired = false
  async function accept(candidate: ExternalTrack, traceTrack?: MusicTraceTrack) {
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
  }
  async function review(evidence: DiscoveryTrack, candidates: ExternalTrack[]) {
    const count = await rememberDurationCandidates(evidence, candidates).catch(() => 0)
    reviewRequired ||= count > 0
  }
  if (!preference) {
    await resolveDiscoveryTrack(track, accept, current)
  } else {
    const choices = preference.policy.download
    const ordered: SourcePolicyId[] = ['soundcloud', 'youtube', 'hitmos_fm', 'spotidownloader']
    const enabled = ordered
      .filter(provider => choices[provider]?.enabled ?? (provider !== 'spotidownloader'))
      .sort((a, b) => (choices[a]?.priority ?? 256) - (choices[b]?.priority ?? 256))
    for (const provider of enabled) {
      if (!current()) return undefined
      if (provider === 'spotidownloader') throw new Error('DOWNLOAD_SPOTI_CONFIRMATION_REQUIRED')
      const providers = discoveryProviders.filter(surface => (
        surface === 'soundcloud' ? 'soundcloud' : 'youtube'
      ) === provider)
      try {
        if (await resolveDiscoveryTrack(track, accept, current, undefined, undefined, review, undefined, undefined, {
          providers,
          allows: candidate => candidate === provider,
        })) break
      } catch (error) {
        if (!(error instanceof Error) || error.message !== 'EXTERNAL_PROVIDER_AUTHENTICATION_REQUIRED') throw error
        authenticationRequired = true
      }
    }
  }
  if (current() && !source && authenticationRequired) throw new Error('EXTERNAL_PROVIDER_AUTHENTICATION_REQUIRED')
  if (current() && !source && reviewRequired) throw new Error('DOWNLOAD_SOURCE_REVIEW_REQUIRED')
  return current() ? source : undefined
}
