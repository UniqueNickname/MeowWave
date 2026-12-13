import { describe, expect, it } from 'vitest'
import { playlistCoverIds } from '../src/pages/workspace/model/usePlaylistArtwork'

describe('playlist artwork references', () => {
  it('uses the selected track before the automatic candidates', () => {
    expect(playlistCoverIds({ cover: 'selected', cover_tracks: ['a', 'b'] })).toEqual(['selected', 'a', 'b'])
  })

  it('deduplicates automatic candidates and keeps insertion order for automatic fallback', () => {
    expect(playlistCoverIds({ cover: 'auto', cover_tracks: ['a', 'a', 'b', 'c', 'd', 'e'] })).toEqual(['a', 'b', 'c', 'd', 'e'])
    expect(playlistCoverIds({})).toEqual([])
  })
})
