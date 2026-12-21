import type { ArtistReleaseVisibility } from '../../../features/discover-music'
import type { CatalogEntry, CatalogTrack, DiscoveryResult, DiscoveryTrack } from '../../../shared/platform'

type ReleaseEntry = Extract<CatalogEntry, { kind: 'release' }>

export function artistPopularVisibility(
  visibility: ArtistReleaseVisibility,
  releases: ReleaseEntry[],
  discovery?: DiscoveryResult,
) {
  const aliases = visibility.aliases.value
  const cards = discovery?.release_card_aliases ?? {}
  function key(id: string) {
    const representative = cards[id] ?? id
    return aliases[representative] ?? aliases[id] ?? representative
  }
  const hidden = new Set(visibility.hidden.value.map(item => key(item.release_id)))
  const providers = new Set<string>()
  const local = new Set<string>()
  const localIds = new Set(releases.map(({ release }) => release.id))
  if (visibility.ready.value) {
    for (const album of discovery?.albums ?? []) {
      const id = key(album.id)
      if (!hidden.has(id)) providers.add(id)
    }
  }
  for (const { release } of releases) {
    const source = release.discovery_id ? key(release.discovery_id) : null
    if (source && (!visibility.ready.value || hidden.has(source))) continue
    local.add(release.id)
    if (source) providers.add(source)
  }

  return {
    discovery(track: DiscoveryTrack) {
      return Boolean(track.album && providers.has(key(track.album.id)))
    },
    local(track: CatalogTrack) {
      const provider = track.metadata?.discovery_album_id
      const catalog = track.metadata?.release_id
      if (provider && (!visibility.ready.value || hidden.has(key(provider)))) return false
      if (catalog && localIds.has(catalog) && !local.has(catalog)) return false
      return Boolean((catalog && local.has(catalog)) || (provider && providers.has(key(provider))))
    },
  }
}
