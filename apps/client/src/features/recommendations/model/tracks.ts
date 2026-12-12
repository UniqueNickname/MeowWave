import type { PlaybackTrack } from '../../../entities/playback-queue'
import type { RecommendationItem } from '../../../shared/platform/recommendations'

export function recommendationTracks(items: RecommendationItem[]): PlaybackTrack[] {
  const seen = new Set<string>()
  return items.flatMap(({ recording, release, display }): PlaybackTrack[] => {
    if (!recording || seen.has(recording.id)) return []
    seen.add(recording.id)
    const metadata = recording.metadata ?? { revision: 0, status: 'incomplete' as const }
    return [{
      kind: 'catalog',
      recording: {
        ...recording,
        metadata: {
          ...metadata,
          album_title: release?.title ?? metadata.album_title ?? display?.album_title,
          release_id: release?.id ?? metadata.release_id,
          artwork_url: metadata.artwork_url ?? display?.artwork_url,
        },
      },
      searchUnregistered: true,
      album: release?.title ?? display?.album_title,
      discoveryArtwork: release ? undefined : display?.artwork_url,
    }]
  })
}
