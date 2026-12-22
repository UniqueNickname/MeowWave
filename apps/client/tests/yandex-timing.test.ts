import type { ImportJob } from '../src/widgets/import-panel/model/importJobTypes'
import { describe, expect, it } from 'vitest'
import { estimateYandexMinutes, recordYandexTiming } from '../src/widgets/import-panel/model/yandexTiming'

function job() {
  const items = [
    { line_id: '1', artists: ['A'] },
    { line_id: '2', artists: ['A'] },
    { line_id: '3', artists: ['B', 'C'] },
    { line_id: '4', artists: [' b ', 'C'] },
    { line_id: '5', artists: ['D'] },
  ]
  return {
    items,
    report: { preview: { items: items.map(item => ({ line_id: item.line_id, payload: item, state: item.line_id === '5' ? 'duplicate' : 'exact' })) } },
    yandexDone: { 1: 'imported' },
    yandexAnalyzed: { a: true },
    yandexElapsedMs: 600000,
  } as unknown as ImportJob
}

describe('yandex import time estimate', () => {
  it('counts unique unprocessed artists once and excludes already analyzed artists and duplicate rows', () => {
    const current = job()
    recordYandexTiming(current, 'artist', 600000)
    recordYandexTiming(current, 'track', 60000)
    expect(estimateYandexMinutes(current)).toBe(23)
    current.yandexAnalyzed = { a: true, b: true, c: true }
    expect(estimateYandexMinutes(current)).toBe(3)
    current.yandexDone = { 1: 'imported', 2: 'imported', 3: 'missing', 4: 'imported' }
    expect(estimateYandexMinutes(current)).toBe(0)
  })

  it('does not extrapolate the old mixed elapsed time when resuming an older import', () => {
    const current = job()
    expect(estimateYandexMinutes(current)).toBeUndefined()
    recordYandexTiming(current, 'track', 2000)
    expect(estimateYandexMinutes(current)).toBeUndefined()
    current.yandexAnalyzed = { a: true, b: true, c: true }
    expect(estimateYandexMinutes(current)).toBe(1)
  })

  it('uses newly measured artist and track costs independently after restoring saved checkpoints', () => {
    const current = job()
    recordYandexTiming(current, 'artist', 120000)
    recordYandexTiming(current, 'artist', 480000)
    recordYandexTiming(current, 'track', 60000)
    recordYandexTiming(current, 'track', 20000)
    const restored = JSON.parse(JSON.stringify(current)) as ImportJob
    expect(estimateYandexMinutes(restored)).toBe(12)
    recordYandexTiming(restored, 'track', 10000)
    expect(estimateYandexMinutes(restored)).toBe(12)
  })
})
