import type { CatalogTrack } from '../../../shared/platform'
import type { RecommendationCollection } from '../../../shared/platform/recommendations'

export function mixCounts(collection: RecommendationCollection, total: number) {
  const familiar = collection.title_vars?.familiar_count
  const fresh = collection.title_vars?.new_count
  if (typeof familiar !== 'number' || typeof fresh !== 'number'
    || !Number.isSafeInteger(familiar) || !Number.isSafeInteger(fresh)
    || familiar < 0 || fresh < 0 || familiar + fresh !== total) return undefined
  return { familiar, fresh }
}

export function mixArtists(tracks: readonly CatalogTrack[]): string[] {
  return [...new Set(tracks.flatMap(track => track.artists.map(artist => artist.name).filter(Boolean)))]
}

export function mixArtworkTracks(tracks: readonly CatalogTrack[]): CatalogTrack[] {
  const selected: CatalogTrack[] = []
  const artists = new Set<string>()
  for (const track of tracks) {
    const ids = track.artists.map(artist => artist.id)
    if (!ids.length || ids.some(id => artists.has(id))) continue
    selected.push(track)
    ids.forEach(id => artists.add(id))
    if (selected.length === 4) return selected
  }
  for (const track of tracks) {
    if (selected.some(item => item.id === track.id)) continue
    selected.push(track)
    if (selected.length === 4) break
  }
  return selected
}
