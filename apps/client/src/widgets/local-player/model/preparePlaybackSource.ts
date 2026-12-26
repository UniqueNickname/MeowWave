import type { PlaybackTrack } from '../../../entities/playback-queue'
import type { ExternalTrack, PlaybackTransport } from '../../../shared/platform'
import { readDiscoverySourceOrder, resolveOrderedDiscoveryTrack } from '../../../features/discover-music'

export type PreparePlaybackSource = (track: PlaybackTrack, generation: number, current: () => boolean) => Promise<boolean | ExternalTrack>

export async function preparePlaybackSource(transport: PlaybackTransport, track: PlaybackTrack, generation: number, current: () => boolean) {
  if (!current()) return false
  if (track.kind === 'catalog') {
    if (track.localOnly) return true
    return transport.prepareCatalog(track.recording.id, generation)
  } else if (track.kind === 'discovery') {
    const known = await transport.readDiscoveryRecording(track.track.id).catch(() => null)
    if (!current()) return false
    if (known?.id) return current() && await transport.prepareCatalog(known.id, generation, true)
    const materialized = await transport.materializeDiscovery(track.track.id).catch(() => null)
    if (!current()) return false
    if (materialized?.id) return transport.prepareCatalog(materialized.id, generation, true)
    // The existing resolver matches versions and caches a descriptor. Its
    // acceptance callback only probes availability, never opens or saves audio.
    let source: ExternalTrack | undefined
    const order = await readDiscoverySourceOrder('playback', transport.sources)
    const resolved = await resolveOrderedDiscoveryTrack(order, track.track, async (candidate, traceTrack) => {
      if (!current() || !await transport.checkSource(candidate, false, traceTrack, 'playback')) return false
      source = candidate
      return current()
    }, current, generation, undefined, undefined, undefined, transport.sources)
    return resolved && source ? source : false
  }
  return true
}
