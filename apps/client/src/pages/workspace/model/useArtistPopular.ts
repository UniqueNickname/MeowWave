import type { PlaybackTrack } from '../../../entities/playback-queue'
import type { ArtistReleaseVisibility } from '../../../features/discover-music'
import type { CatalogSearchEntry, DiscoveryResult } from '../../../shared/platform'
import { computed } from 'vue'
import { catalogPlaybackTracks } from '../../../entities/playback-queue'
import { artistPopularVisibility } from './artistPopularVisibility'

type LocalTrack = Extract<CatalogSearchEntry, { kind: 'recording' }>

export function useArtistPopular(options: {
  canonical: () => boolean
  settling: () => boolean
  local: () => LocalTrack[]
  discovery: () => DiscoveryResult | undefined
  releases: () => Extract<CatalogSearchEntry, { kind: 'release' }>[]
  visibility: () => ArtistReleaseVisibility | undefined
  localOnly: () => boolean
  downloaded: () => ReadonlySet<string> | undefined
}) {
  const filter = computed(() => {
    const visibility = options.visibility()
    return visibility ? artistPopularVisibility(visibility, options.releases(), options.discovery()) : undefined
  })
  const artistTracks = computed(() => {
    const criteria = filter.value
    return options.local().filter(item => !criteria || criteria.local(item.recording)).slice(0, 10)
  })
  const popularDiscovery = computed(() => {
    const criteria = filter.value
    return (options.discovery()?.tracks ?? []).filter(track => !criteria || criteria.discovery(track)).slice(0, 10)
  })
  const showGroupPopular = computed(() => options.canonical() && !options.settling()
    && !artistTracks.value.length && popularDiscovery.value.length > 0)
  const artistQueue = computed<PlaybackTrack[]>(() => {
    if (!options.canonical() || options.settling()) return []
    if (showGroupPopular.value) {
      return popularDiscovery.value.map(track => ({ kind: 'discovery', track }))
    }
    const localOnly = options.localOnly()
    const downloaded = options.downloaded()
    const rows = artistTracks.value.map(item => item.recording)
    return catalogPlaybackTracks(localOnly ? rows.filter(track => downloaded?.has(track.id)) : rows, { localOnly })
  })
  return { artistTracks, popularDiscovery, showGroupPopular, artistQueue }
}
