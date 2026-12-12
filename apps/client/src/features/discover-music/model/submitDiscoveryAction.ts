import type { DiscoveryTrack } from '../../../shared/platform'
import { requestExternalAction } from '../../../shared/platform'
import { resolveDiscoveryTrack } from './resolveDiscoveryTrack'
import { queueSourceCheck } from './searchQueue'

export async function submitDiscoveryAction(
  track: DiscoveryTrack,
  action: 'like' | 'download',
  current: () => boolean,
  excluded: ReadonlySet<string> = new Set(),
) {
  let source: string | undefined
  await resolveDiscoveryTrack(track, async (candidate) => {
    const key = `external:${candidate.provider}:${candidate.external_id}`
    if (excluded.has(key) || await queueSourceCheck(candidate, current) !== true || !current()) return false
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
  }, current)
  return current() ? source : undefined
}
