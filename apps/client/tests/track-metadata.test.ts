import type { CatalogTrack } from '../src/shared/platform/catalog'
import { describe, expect, it } from 'vitest'
import { mergeTrackMetadata } from '../src/entities/catalog-entry/model/metadataStore'
import { recommendationTracks } from '../src/features/recommendations/model/tracks'

const original: CatalogTrack = { id: 'song', title: 'Song', artists: [], version_kind: 'unknown' }
const recovered: CatalogTrack = {
  ...original,
  artists: [{ id: 'artist', name: 'Artist' }],
  metadata: { revision: 2, status: 'provider', album_title: 'Album', discovery_id: '123' },
}

describe('shared track metadata', () => {
  it('replaces an old queue snapshot and rejects stale API results', () => {
    expect(mergeTrackMetadata(original, recovered)).toEqual(recovered)
    expect(mergeTrackMetadata(recovered, original)).toEqual(recovered)
  })
  it('does not retain an obsolete album after a newer catalog revision', () => {
    const newer: CatalogTrack = { ...recovered, metadata: { revision: 3, status: 'catalog' } }
    expect(mergeTrackMetadata(recovered, newer)).toEqual(newer)
  })
  it('preserves metadata carried by legacy recommendation items', () => {
    const tracks = recommendationTracks([{
      position: 1,
      provider_source_ids: [],
      scoring_source: { kind: 'metadata' },
      recording_id: 'song',
      recording: { ...original, artists: [], added_at: '2026-01-01T00:00:00Z' },
      display: { album_title: 'Album', artwork_url: 'https://cdn-images.dzcdn.net/images/cover/test.jpg' },
    }])
    expect(tracks[0]).toMatchObject({ recording: { metadata: { album_title: 'Album' } } })
  })
})
