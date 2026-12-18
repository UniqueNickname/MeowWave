import type { RecommendationItem } from '../src/shared/platform/recommendations'
import { expect, it, vi } from 'vitest'
import { hasMoreWeeklyReleases, weeklyReleaseCards } from '../src/features/recommendations/model/weeklyReleaseCards'

function item(id: string): RecommendationItem {
  return { position: 0, provider_source_ids: [], release: { id, title: id, type: 'album', artists: [] } }
}

it('counts unique cards rather than recommendation rows', async () => {
  const items = [item('first'), { position: 1, provider_source_ids: [] }, item('first')]
  expect(weeklyReleaseCards(items).map(release => release.id)).toEqual(['first'])
  await expect(hasMoreWeeklyReleases(1, async () => ({ items, has_more: false }), () => true)).resolves.toBe(false)
})

it('checks the next page when the first page is not larger than the carousel', async () => {
  const read = vi.fn()
    .mockResolvedValueOnce({ items: [item('first')], has_more: true, next_cursor: 'second' })
    .mockResolvedValueOnce({ items: [item('second')], has_more: true, next_cursor: 'third' })
  await expect(hasMoreWeeklyReleases(1, read, () => true)).resolves.toBe(true)
  expect(read.mock.calls).toEqual([[undefined], ['second']])
})

it('does not infer additional cards from a cached cursor', async () => {
  const read = vi.fn().mockResolvedValue({ items: [item('first')], cached: true, has_more: true, next_cursor: 'second' })
  await expect(hasMoreWeeklyReleases(1, read, () => true)).resolves.toBe(false)
  expect(read).toHaveBeenCalledTimes(1)
})
