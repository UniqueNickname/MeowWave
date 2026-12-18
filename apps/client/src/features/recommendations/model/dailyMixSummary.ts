import type { CatalogTrack } from '../../../shared/platform'
import type { RecommendationCollection } from '../../../shared/platform/recommendations'

export function dailyMixWeekday(collection: RecommendationCollection, locale: string) {
  const published = new Date(collection.published_at)
  if (!Number.isNaN(published.getTime())) return published.toLocaleDateString(locale, { weekday: 'long' })
  const slot = new Date(`${collection.slot}T00:00:00Z`)
  if (!Number.isNaN(slot.getTime())) return slot.toLocaleDateString(locale, { weekday: 'long', timeZone: 'UTC' })
  return undefined
}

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

// Stable pseudorandom order per snapshot: reopening a page does not reshuffle its cover.
function artworkRank(seed: string, id: string): number {
  let hash = 2166136261
  for (const char of `${seed}/${id}`) hash = Math.imul(hash ^ char.charCodeAt(0), 16777619) >>> 0
  hash = Math.imul(hash ^ (hash >>> 16), 0x45D9F3B)
  return (hash ^ (hash >>> 16)) >>> 0
}

export function snapshotArtworkOrder<T extends { id: string }>(items: readonly T[], seed: string): T[] {
  return [...items].sort((a, b) => artworkRank(seed, a.id) - artworkRank(seed, b.id) || a.id.localeCompare(b.id))
}

export function mixArtworkTracks(tracks: readonly CatalogTrack[], seed?: string): CatalogTrack[] {
  const ordered = seed ? snapshotArtworkOrder(tracks, seed) : tracks
  const selected: CatalogTrack[] = []
  const artists = new Set<string>()
  for (const track of ordered) {
    const ids = track.artists.map(artist => artist.id)
    if (!ids.length || ids.some(id => artists.has(id))) continue
    selected.push(track)
    ids.forEach(id => artists.add(id))
    if (selected.length === 4) return selected
  }
  for (const track of ordered) {
    if (selected.some(item => item.id === track.id)) continue
    selected.push(track)
    if (selected.length === 4) break
  }
  return selected
}
