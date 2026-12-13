import type { RecommendationItem } from '../src/shared/platform/recommendations'
import { describe, expect, it, vi } from 'vitest'
import { readCollectionSnapshot } from '../src/features/recommendations/model/collectionSnapshot'

function item(position: number): RecommendationItem {
  return { position, provider_source_ids: [], scoring_source: { kind: 'metadata' } }
}

describe('recommendation snapshot', () => {
  it('reads every page of the selected snapshot, not the current daily slot', async () => {
    const read = vi.fn().mockResolvedValueOnce({ items: [item(0)], has_more: true, next_cursor: 'next' })
      .mockResolvedValueOnce({ items: [item(1)], has_more: false, cached: true })
    expect(await readCollectionSnapshot('older-snapshot', () => true, read)).toEqual({ items: [item(0), item(1)], cached: true, collection: undefined })
    expect(read.mock.calls).toEqual([['older-snapshot', false, undefined], ['older-snapshot', false, 'next']])
  })

  it('rejects repeated cursors and cancels stale navigation', async () => {
    const read = vi.fn().mockResolvedValue({ items: [], has_more: true, next_cursor: 'repeat' })
    await expect(readCollectionSnapshot('snapshot', () => true, read)).rejects.toThrow('Invalid collection cursor')
    expect(await readCollectionSnapshot('snapshot', () => false, read)).toBeUndefined()
  })
})
