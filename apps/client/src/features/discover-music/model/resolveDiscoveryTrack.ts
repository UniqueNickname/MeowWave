import type { DiscoveryTrack, ExternalTrack, MusicSearchProvider } from '../../../shared/platform'
import { readDiscoverySource, rememberDiscoverySource } from '../../../shared/platform'
import { matchDiscoveryCandidates } from '../../../shared/platform/discovery'
import { reportMusicResolution } from '../../../shared/platform/music'
import { queueSearch } from './searchQueue'

export const discoveryProviders: MusicSearchProvider[] = ['hitmoz', 'hitmos_fm', 'soundcloud', 'youtube_music', 'youtube']

// Metadata is not an audio descriptor. Search only for the selected recording,
// then try compatible full-audio candidates in priority order.
export async function resolveDiscoveryTrack(
  track: DiscoveryTrack,
  accept: (candidate: ExternalTrack) => Promise<boolean>,
  isCurrent: () => boolean,
  generation?: number,
): Promise<boolean> {
  const query = Array.from(`${track.artist.name} ${track.title}`).slice(0, 200).join('')
  const seen = new Set<string>()
  async function tryCandidate(candidate: ExternalTrack) {
    if (!isCurrent()) return false
    const key = `${candidate.provider}:${candidate.external_id}`
    if (seen.has(key)) return false
    seen.add(key)
    if (!await accept(candidate).catch((error: unknown) => {
      console.warn('[music] candidate rejected', candidate.provider, candidate.external_id, error)
      return false
    })) return false
    if (isCurrent()) await rememberDiscoverySource(track, candidate).catch(() => {})
    return isCurrent()
  }

  const hint = await readDiscoverySource(track).catch((error: unknown) => {
    console.warn('[music] source hint unavailable', error)
    return null
  })
  // Native hint reads validate identity using the same Rust matcher.
  if (hint && await tryCandidate(hint)) return true
  async function search(provider: MusicSearchProvider, query: string) {
    if (!isCurrent()) return false
    const candidates = await queueSearch(provider, query, isCurrent, generation).catch((error: unknown) => {
      console.warn('[music] provider search failed', provider, error)
      return undefined
    })
    if (!isCurrent()) return false
    if (!candidates) return false
    const matches = await matchDiscoveryCandidates(track, candidates).catch((error: unknown) => {
      console.warn('[music] native candidate matching failed', error)
      return []
    })
    for (const candidate of matches) {
      if (!isCurrent()) return false
      if (await tryCandidate(candidate)) {
        await reportMusicResolution(provider, candidates.length, matches.length, true).catch(() => {})
        return true
      }
    }
    await reportMusicResolution(provider, candidates.length, matches.length, false).catch(() => {})
    return false
  }

  for (const provider of discoveryProviders) {
    if (!isCurrent()) return false
    if (await search(provider, query)) return true
  }
  if (!track.album?.title || !isCurrent()) return false
  const releaseQuery = Array.from(`${track.title} ${track.album.title}`).slice(0, 200).join('')
  return releaseQuery !== query && await search('youtube', releaseQuery)
}
