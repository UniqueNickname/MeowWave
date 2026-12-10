import type { DiscoveryTrack, ExternalTrack, MusicSearchProvider } from '../../../shared/platform'
import { readDiscoverySource, rememberDiscoverySource } from '../../../shared/platform'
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
  async function tryCandidate(candidate: ExternalTrack) {
    if (!isCurrent() || !matchesDiscoveryTrack(track, candidate)) return false
    const key = `${candidate.provider}:${candidate.external_id}`
    if (seen.has(key)) return false
    seen.add(key)
    if (!await accept(candidate).catch(() => false)) return false
    if (isCurrent()) await rememberDiscoverySource(track, candidate).catch(() => {})
    return isCurrent()
  }

  const hint = await readDiscoverySource(track).catch(() => null)
  if (hint && await tryCandidate(hint)) return true
  for (const provider of discoveryProviders) {
    if (!isCurrent()) return false
    const candidates = await queueSearch(provider, query, isCurrent).catch(() => undefined)
    if (!isCurrent()) return false
    for (const candidate of candidates ?? []) {
      if (!isCurrent()) return false
      if (await tryCandidate(candidate)) return true
    }
  }
  return false
}
