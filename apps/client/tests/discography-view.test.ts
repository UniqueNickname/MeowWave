import type { DiscographyFilter } from '../src/features/discover-music/model/discographyView'
import { describe, expect, it } from 'vitest'
import { selectDiscography } from '../src/features/discover-music/model/discographyView'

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

  it('keeps every loaded release when there is no filter', () => {
    const entries = Array.from({ length: 126 }, (_, i) => ({ title: `Release ${i}`, date: '2026-01-01' }))
    const results = selectDiscography([{ label: 'artistAlbums', items: entries }], 'all', '', 'newest', entry => entry.title)
    expect(results).toHaveLength(126)
    expect(new Set(results.map(result => result.entry))).toEqual(new Set(entries))
  })
})
