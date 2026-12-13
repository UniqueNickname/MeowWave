import type { CatalogTrack } from '../src/shared/platform'
import type { RecommendationCollection } from '../src/shared/platform/recommendations'
import { describe, expect, it } from 'vitest'
import { mixArtists, mixArtworkTracks, mixCounts, snapshotArtworkOrder } from '../src/features/recommendations/model/dailyMixSummary'

const collection: RecommendationCollection = {
  id: 'mix', kind: 'daily_mix', slot: '2026-12-13', published_at: '2026-12-13T00:00:00Z',
  config_version: 'fixture', state: 'partial',
}

function track(id: string, artist: string): CatalogTrack {
  return { id, title: id, version_kind: 'unknown', artists: [{ id: artist, name: artist }] }
}

describe('daily mix summary', () => {
  it('only displays counts from the published snapshot when they match its tracks', () => {
    expect(mixCounts({ ...collection, title_vars: { familiar_count: 2, new_count: 3 } }, 5)).toEqual({ familiar: 2, fresh: 3 })
    expect(mixCounts({ ...collection, title_vars: { familiar_count: 2, new_count: 3 } }, 4)).toBeUndefined()
    expect(mixCounts(collection, 5)).toBeUndefined()
  })

  it('keeps the snapshot collage stable across navigation and reordered input', () => {
    const tracks = Array.from({ length: 12 }, (_, i) => track(String(i), String(i)))
    const first = mixArtworkTracks(tracks, 'snapshot-a').map(item => item.id)
    expect(first).toHaveLength(4)
    expect(mixArtworkTracks([...tracks].reverse(), 'snapshot-a').map(item => item.id)).toEqual(first)
    expect(snapshotArtworkOrder(tracks, 'snapshot-b').map(item => item.id)).not.toEqual(snapshotArtworkOrder(tracks, 'snapshot-a').map(item => item.id))
  })

  it('selects up to four covers deterministically, preferring different artists', () => {
    const tracks = [track('1', 'A'), track('2', 'A'), track('3', 'B'), track('4', 'C'), track('5', 'D')]
    expect(mixArtworkTracks(tracks).map(item => item.id)).toEqual(['1', '3', '4', '5'])
    expect(mixArtworkTracks(tracks.slice(0, 2)).map(item => item.id)).toEqual(['1', '2'])
    expect(mixArtists(tracks)).toEqual(['A', 'B', 'C', 'D'])
  })
})
