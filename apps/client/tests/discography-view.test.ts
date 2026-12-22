import type { DiscographyFilter } from '../src/features/discover-music/model/discographyView'
import { describe, expect, it } from 'vitest'
import { discographyColumns, discographyPageCount, discographyPageLinks, selectDiscography } from '../src/features/discover-music/model/discographyView'

const album = { title: 'Mori Album', date: '2023-01-01' }
const single = { title: 'Mori Single', date: '2025-01-01' }
const guest = { title: 'Guest Appearance', date: '2024-01-01' }
const unknown = { title: 'Other Edition', date: null }
const groups = [
  { label: 'artistAlbums' as const, items: [album] },
  { label: 'artistSingles' as const, items: [single] },
  { label: 'artistGuestReleases' as const, items: [guest] },
  { label: 'artistOtherReleases' as const, items: [unknown] },
]
const titleFor = (entry: { title: string }) => entry.title === album.title ? 'Alternate Album' : entry.title

describe('discography view', () => {
  it('sorts all distinct releases by date and keeps unknown dates last', () => {
    expect(selectDiscography(groups, 'all', '', 'newest', titleFor).map(item => item.entry)).toEqual([single, guest, album, unknown])
    expect(selectDiscography(groups, 'all', '', 'oldest', titleFor).map(item => item.entry)).toEqual([album, guest, single, unknown])
  })

  it('filters each group without losing guests or other editions', () => {
    for (const group of groups)
      expect(selectDiscography(groups, group.label as DiscographyFilter, '', 'newest', titleFor).map(item => item.entry)).toEqual(group.items)
    expect(selectDiscography(groups, 'artistAlbums', 'guest', 'newest', titleFor)).toEqual([])
    expect(selectDiscography(groups, 'all', 'ＭＯＲＩ', 'newest', titleFor).map(item => item.entry)).toEqual([single, album])
    expect(selectDiscography(groups, 'all', 'alternate', 'newest', titleFor).map(item => item.entry)).toEqual([album])
  })

  it('uses two rows based on actual available width and compresses long page navigation', () => {
    expect(discographyColumns(1500, 150, 18)).toBe(9)
    expect(discographyColumns(1070, 150, 18)).toBe(6)
    expect(discographyColumns(90, 150, 18)).toBe(1)
    expect(discographyPageCount(126, 18)).toBe(7)
    expect(discographyPageCount(0, 12)).toBe(1)
    expect(discographyPageLinks(6, 12)).toEqual([1, 2, 'gap', 5, 6, 7, 'gap', 11, 12])
  })
})
