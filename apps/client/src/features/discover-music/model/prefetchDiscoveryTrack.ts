import type { DiscoveryTrack } from '../../../shared/platform'
import { checkMusicSource, prefetchMusic, readDiscoverySource, rememberDiscoverySource } from '../../../shared/platform'
import { readDiscoveryRecording } from '../../../shared/platform/catalog'
import { matchDiscoveryCandidates } from '../../../shared/platform/discovery'

// Speculation is deliberately limited to direct HTTP adapters. Never start a
// yt-dlp process, download audio, change playback or enqueue a library intent.
export async function prefetchDiscoveryTrack(track: DiscoveryTrack, isCurrent: () => boolean) {
  if (!isCurrent()) return
  const known = await readDiscoveryRecording(track.id).catch(() => null)
  if (!isCurrent() || known?.id) return
  const hint = await readDiscoverySource(track).catch(() => null)
  if (hint) {
    if (track.album) await rememberDiscoverySource(track, hint).catch(() => {})
    return
  }
  const query = Array.from(`${track.artist.name} ${track.title}`).slice(0, 200).join('')
  for (const provider of ['hitmos_fm'] as const) {
    if (!isCurrent()) return
    const candidates = await prefetchMusic(provider, query).catch(() => [])
    if (!isCurrent()) return
    // A speculative job only probes the best two exact candidates per source.
    const matches = await matchDiscoveryCandidates(track, candidates).catch(() => [])
    for (const candidate of matches.slice(0, 2)) {
      if (!isCurrent()) return
      const available = await checkMusicSource(candidate, true).catch(() => false)
      if (!isCurrent()) return
      if (available) {
        await rememberDiscoverySource(track, candidate).catch(() => {})
        return
      }
    }
  }
}
