import type { RadioLaunchSeed } from '../../../shared/platform/recommendations'
import { readCatalogArtwork, readCatalogMetadata, readCatalogPage } from '../../../shared/platform/catalog'
import { discoverCatalog, readDiscoveryArtwork } from '../../../shared/platform/discovery'
import { readRecommendationStations } from '../../../shared/platform/recommendations'

async function providerArtwork(url?: string | null) {
  return url ? readDiscoveryArtwork(url).catch(() => null) : null
}

async function discoveryArtistArtwork(id: string) {
  const result = await discoverCatalog({ scope: 'artist', id }).catch(() => undefined)
  const artist = result?.artists.find(item => item.id === id)
    ?? result?.tracks.find(item => item.artist.id === id)?.artist
  return providerArtwork(artist?.artwork)
}

export async function readRadioSeedArtwork(kind: RadioLaunchSeed, id: string, offline = false): Promise<string | null> {
  if (offline) return kind === 'recording' ? readCatalogArtwork('recording', id, true, true).catch(() => null) : null
  if (kind === 'discovery_artist') return discoveryArtistArtwork(id)
  if (kind === 'recording') {
    const local = await readCatalogArtwork('recording', id, true).catch(() => null)
    if (local) return local
    const metadata = await readCatalogMetadata([id]).catch(() => undefined)
    const image = await providerArtwork(metadata?.[id]?.metadata?.artwork_url)
    if (image) return image
  }
  const page = await readRecommendationStations().catch(() => undefined)
  const station = page?.items.find(item => item.seed_kind === kind && item.seed_id === id)
  const image = await providerArtwork(station?.artwork_url)
  if (image || kind !== 'artist') return image

  const catalog = await readCatalogPage({ kind: 'artist', id, title: '' }, null).catch(() => undefined)
  const artists = catalog?.items.flatMap(item => item.kind === 'artist' ? [item.artist] : item.kind === 'recording' ? item.recording.artists : item.release.artists)
  const artist = artists?.find(item => item.id === id && item.artwork) ?? artists?.find(item => item.id === id)
  return await providerArtwork(artist?.artwork) ?? (artist?.discovery_id ? discoveryArtistArtwork(artist.discovery_id) : null)
}
