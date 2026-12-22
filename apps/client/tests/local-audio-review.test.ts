import type { AudioReviewDraft, AudioReviewFlag, ScanRow } from '../src/shared/platform'
import type { AudioCandidate, AudioMatch } from '../src/widgets/import-panel/model/localAudioMatching'
import { describe, expect, it } from 'vitest'
import { audioChoices, effectiveOrigin, manualAudioCandidate, reviewGroups, selectableAudioCandidate, validOrigin } from '../src/widgets/import-panel/model/localAudioReview'

const choice = { title: 'Ocean', recording_id: 'cbeeafda-5f95-4a02-99d7-c326099bb4b0' }

describe('local audio import review', () => {
  it('counts all 25,000 files by filter, keeping order and explicit exclusions', () => {
    const flags = Array.from({ length: 25_000 }, (_, index): AudioReviewFlag => {
      if (index === 21) return 'duplicate'
      return index === 100 ? 'error' : 'ready'
    })
    const matches = new Map<number, AudioMatch>([
      [0, { state: 'unique', candidates: [] }],
      [3, { state: 'conflict', candidates: [] }],
      [8, { state: 'unknown', candidates: [] }],
      [120, { state: 'duplicate', candidates: [] }],
    ])
    const draft: AudioReviewDraft = { revision: 2, confirmed: null, origin: 'Monochrome', decisions: {
      7: { excluded: true, choice: null, origin: { kind: 'batch' } },
      24_999: { excluded: false, choice, origin: { kind: 'local' } },
    } }
    const groups = reviewGroups(flags, matches, draft)
    expect(groups.all).toHaveLength(25_000)
    expect(groups.matched).toEqual([0, 24_999])
    expect(groups.ambiguous).toEqual([3])
    expect(groups.unknown).toEqual([8])
    expect(groups.duplicate).toEqual([21, 120])
    expect(groups.excluded).toEqual([7])
    expect(groups.error).toEqual([100])
    expect(groups.pending).toHaveLength(24_992)
  })

  it('keeps declared audio labels independent from the selected candidate', () => {
    expect(effectiveOrigin('Monochrome', { kind: 'local' })).toBeNull()
    expect(effectiveOrigin('Bandcamp', { kind: 'custom', value: 'Nyaa.si' })).toBe('Nyaa.si')
    expect(effectiveOrigin('Bandcamp', { kind: 'batch' })).toBe('Bandcamp')
    expect(effectiveOrigin(null, { kind: 'batch' })).toBeNull()
    expect(validOrigin('🎵'.repeat(80))).toBe(true)
    expect(validOrigin('🎵'.repeat(81))).toBe(false)
    expect(validOrigin('A\u2028B')).toBe(false)
    expect(validOrigin('\tA')).toBe(false)
  })

  it('only offers canonical compatible recordings and reports repeated bindings', () => {
    const row = { file: { bytes: 42, sha256: 'fixture' }, tags: { title: 'Ocean', duration_ms: 120_000, artists: ['Artist'] } } as ScanRow
    const candidate: AudioCandidate = { title: 'Ocean', duration: 120_000, artists: ['Artist'], kind: 'canonical', id: choice.recording_id,
      evidence: 'catalog' }
    expect(selectableAudioCandidate(row, candidate)).toBe(true)
    expect(selectableAudioCandidate(row, { ...candidate, kind: 'discovery' })).toBe(false)
    expect(selectableAudioCandidate(row, { ...candidate, duration: 130_000 })).toBe(false)
    expect(selectableAudioCandidate(row, { ...candidate, version: 'live' })).toBe(false)
    expect(manualAudioCandidate(row, { ...candidate, title: 'Corrected title' })).toBe(true)
    expect(manualAudioCandidate(row, { ...candidate, duration: 130_000 })).toBe(false)
    const selected = { choice, origin: { kind: 'local' } as const, excluded: false }
    expect(audioChoices({ revision: 0, origin: null, confirmed: null, decisions: {
      1: selected, 2: selected, 3: { ...selected, excluded: true },
    } })).toEqual({ count: 2, repeated: new Set([1, 2]) })
  })
})
