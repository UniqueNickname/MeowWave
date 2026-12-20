import type { RecommendationItem } from '../src/shared/platform/recommendations'
import { expect, it, vi } from 'vitest'
import { hasMoreWeeklyReleases, weeklyReleaseCards } from '../src/features/recommendations/model/weeklyReleaseCards'

function item(position: number, id?: string): RecommendationItem {
  return {
    position,
    provider_source_ids: [],
    scoring_source: { kind: 'metadata' },
    release: id === undefined
      ? undefined
      : { id, group_id: id, title: id, type: 'album', artists: [], release_date: '2026-12-18', date_precision: 'day' },
  }
}

it('counts unique cards rather than recommendation rows', async () => {
  const items = [item(0, 'first'), item(1), item(2, 'first')]
  expect(weeklyReleaseCards(items).map(release => release.id)).toEqual(['first'])
  await expect(hasMoreWeeklyReleases(1, async () => ({ items, has_more: false }), () => true)).resolves.toBe(false)
})

it('checks the next page when the first page is not larger than the carousel', async () => {
  const read = vi.fn()
    .mockResolvedValueOnce({ items: [item(0, 'first')], has_more: true, next_cursor: 'second' })
    .mockResolvedValueOnce({ items: [item(1, 'second')], has_more: true, next_cursor: 'third' })
  await expect(hasMoreWeeklyReleases(1, read, () => true)).resolves.toBe(true)
  expect(read.mock.calls).toEqual([[undefined], ['second']])
})

it('does not infer additional cards from a cached cursor', async () => {
  const read = vi.fn().mockResolvedValue({ items: [item(0, 'first')], cached: true, has_more: true, next_cursor: 'second' })
  await expect(hasMoreWeeklyReleases(1, read, () => true)).resolves.toBe(false)
  expect(read).toHaveBeenCalledTimes(1)
})
