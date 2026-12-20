import type { PlaybackTrack } from '../../../entities/playback-queue'
import type { CatalogSearchEntry, DiscoveryResult } from '../../../shared/platform'
import { computed } from 'vue'
import { catalogPlaybackTracks } from '../../../entities/playback-queue'

type LocalTrack = Extract<CatalogSearchEntry, { kind: 'recording' }>

export function useArtistPopular(options: {
  canonical: () => boolean
  settling: () => boolean
  local: () => LocalTrack[]
  discovery: () => DiscoveryResult | undefined
  localOnly: () => boolean
  downloaded: () => ReadonlySet<string> | undefined
}) {
  const artistTracks = computed(() => options.local().slice(0, 10))
  const showGroupPopular = computed(() => options.canonical() && !options.settling()
    && !artistTracks.value.length && Boolean(options.discovery()?.tracks.length))
  const artistQueue = computed<PlaybackTrack[]>(() => {
    if (!options.canonical() || options.settling()) return []
    if (showGroupPopular.value) {
      return (options.discovery()?.tracks ?? []).slice(0, 10).map(track => ({ kind: 'discovery', track }))
    }
    const localOnly = options.localOnly()
    const downloaded = options.downloaded()
    const rows = artistTracks.value.map(item => item.recording)
    return catalogPlaybackTracks(localOnly ? rows.filter(track => downloaded?.has(track.id)) : rows, { localOnly })
  })
  return { artistTracks, showGroupPopular, artistQueue }
}
