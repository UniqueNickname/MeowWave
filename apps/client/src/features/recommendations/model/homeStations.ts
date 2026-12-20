import type { RecommendationStation } from '../../../shared/platform/recommendations'

export function distinctRadioStations(stations: readonly RecommendationStation[]): RecommendationStation[] {
  const seen = new Set<string>()
  return stations.filter((station) => {
    const key = `${station.seed_kind}:${station.seed_id}`
    if (!station.title?.trim() || seen.has(key)) return false
    seen.add(key)
    return true
  })
}

export function interleaveRadioStations(stations: readonly RecommendationStation[]): RecommendationStation[] {
  const distinct = distinctRadioStations(stations)
  const recordings = distinct.filter(station => station.seed_kind === 'recording').slice(0, 5)
  const artists = distinct.filter(station => station.seed_kind === 'artist').slice(0, 5)
  return Array.from({ length: Math.max(recordings.length, artists.length) }, (_, index) =>
    [recordings[index], artists[index]].filter((station): station is RecommendationStation => Boolean(station)),
  ).flat()
}
