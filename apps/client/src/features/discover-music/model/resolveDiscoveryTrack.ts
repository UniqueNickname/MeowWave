import type { DiscoveryTrack, ExternalTrack, MusicSearchProvider } from '../../../shared/platform'
import { matchesDiscoveryTrack } from './recordingIdentity'
import { queueSearch } from './searchQueue'

export const discoveryProviders: MusicSearchProvider[] = ['hitmoz', 'hitmos_fm', 'soundcloud', 'youtube_music', 'youtube']

// Metadata is not an audio descriptor. Search only for the selected recording,
// then try compatible full-audio candidates in priority order.
export async function resolveDiscoveryTrack(
  track: DiscoveryTrack,
  accept: (candidate: ExternalTrack) => Promise<boolean>,
  isCurrent: () => boolean,
): Promise<boolean> {
  const query = Array.from(`${track.artist.name} ${track.title}`).slice(0, 200).join('')
  const seen = new Set<string>()
  for (const provider of discoveryProviders) {
    if (!isCurrent()) return false
    const candidates = await queueSearch(provider, query, isCurrent).catch(() => undefined)
    if (!isCurrent()) return false
    for (const candidate of candidates ?? []) {
      if (!isCurrent()) return false
      const key = `${candidate.provider}:${candidate.external_id}`
      if (seen.has(key) || !matchesDiscoveryTrack(track, candidate)) continue
      seen.add(key)
      if (await accept(candidate).catch(() => false)) return isCurrent()
    }
  }
  return false
}
