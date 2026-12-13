import type { RecommendationCollection } from '../src/shared/platform/recommendations'
import { describe, expect, it } from 'vitest'
import { thematicArtwork } from '../src/features/recommendations/model/thematicArtwork'
import { latestThematicCollections, thematicTitleKey } from '../src/features/recommendations/model/thematicCollections'

function collection(id: string, slot: string, template_id = id): RecommendationCollection {
  return { id, kind: 'thematic', slot, template_id, published_at: '2026-12-13T00:00:00Z', state: 'partial', config_version: 'fixture' }
}

describe('thematic collections', () => {
  it('uses stable locally generated artwork independent of the snapshot', () => {
    expect(thematicArtwork('rock')).toBe(thematicArtwork('rock'))
    expect(thematicArtwork('rock')).not.toBe(thematicArtwork('metal'))
    expect(thematicArtwork('<script>')).not.toContain('script')
  })

  it('only shows the newest available slot and keeps one card per template', () => {
    const first = collection('first', '2026-12-13', 'rock')
    const second = collection('second', '2026-12-13', 'metal')
    expect(latestThematicCollections([
      { ...first, state: 'stale' }, first, collection('duplicate', first.slot, 'rock'), second, collection('old', '2026-12-10'),
    ])).toEqual([first, second])
  })

  it('limits the shelf to six and localizes only known keys', () => {
    const items = Array.from({ length: 10 }, (_, index) => collection(String(index), '2026-12-13'))
    expect(latestThematicCollections(items)).toEqual(items.slice(0, 6))
    expect(thematicTitleKey({ ...items[0]!, title_vars: { title_key: 'thematic.rock' } })).toBe('thematicRock')
    expect(thematicTitleKey({ ...items[0]!, title_vars: { title_key: '__proto__' } })).toBe('recommendationThematic')
  })
})
