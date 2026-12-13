import { describe, expect, it } from 'vitest'
import { playlistCoverIds } from '../src/pages/workspace/model/usePlaylistArtwork'

describe('playlist artwork references', () => {
  it('uses the selected track instead of the automatic candidates', () => {
    expect(playlistCoverIds({ cover: 'selected', cover_tracks: ['a', 'b'] })).toEqual(['selected'])
  })

  it('deduplicates automatic candidates and limits the collage to four', () => {
    expect(playlistCoverIds({ cover: 'auto', cover_tracks: ['a', 'a', 'b', 'c', 'd', 'e'] })).toEqual(['a', 'b', 'c', 'd'])
    expect(playlistCoverIds({})).toEqual([])
  })
})
