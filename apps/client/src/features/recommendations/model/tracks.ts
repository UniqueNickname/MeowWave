import type { PlaybackTrack } from '../../../entities/playback-queue'
import type { RecommendationItem } from '../../../shared/platform/recommendations'

export function recommendationTracks(items: RecommendationItem[]): PlaybackTrack[] {
  const seen = new Set<string>()
  return items.flatMap(({ recording, release, display }): PlaybackTrack[] => {
    if (!recording || seen.has(recording.id)) return []
    seen.add(recording.id)
    return [{
      kind: 'catalog', recording, searchUnregistered: true,
      album: release?.title ?? display?.album_title,
      discoveryArtwork: release ? undefined : display?.artwork_url,
    }]
  })
}
