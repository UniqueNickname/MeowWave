import type { AndroidRecommendation, AndroidRecommendationItem, AndroidTrack } from '../../../shared/platform'

/** WebView 74 supports getRandomValues but not randomUUID. */
export function personalOperationId() {
  const bytes = crypto.getRandomValues(new Uint8Array(16))
  bytes[6] = (bytes[6]! & 15) | 64
  bytes[8] = (bytes[8]! & 63) | 128
  const hex = Array.from(bytes, value => value.toString(16).padStart(2, '0')).join('')
  return `${hex.slice(0, 8)}-${hex.slice(8, 12)}-${hex.slice(12, 16)}-${hex.slice(16, 20)}-${hex.slice(20)}`
}
export function personalTracks(items: AndroidRecommendationItem[]): AndroidTrack[] {
  return items.flatMap((item) => {
    const track = item.recording
    if (!track?.id) return []
    return [{ id: track.id, title: track.title, duration_ms: track.duration_ms ?? undefined, artists: track.artists.map(artist => ({ id: artist.id, name: artist.name })), metadata: track.metadata as AndroidTrack['metadata'], position: item.position }]
  })
}
export function collectionContext(kind: AndroidRecommendation['kind']) {
  return kind === 'daily_mix' ? 'mix' : kind === 'weekly_releases' ? 'weekly' : kind
}
