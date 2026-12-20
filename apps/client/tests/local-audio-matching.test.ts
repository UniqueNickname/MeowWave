import type { ScanRow } from '../src/shared/platform'
import { describe, expect, it } from 'vitest'
import { classifyLocalAudio } from '../src/widgets/import-panel/model/localAudioMatching'

const row: ScanRow = {
  name: 'fixture.flac', file: { bytes: 42, sha256: 'a'.repeat(64) }, modified_ms: 1,
  tags: { title: 'Песня / Song', artists: ['Becko'], album: 'Album', duration_ms: 180_000,
    album_artists: [], composers: [], disc: 1, track: 1, mbid: 'b8b1ec13-df83-4ed4-9aab-f5bcd323a187', isrc: null, cover: null },
  sidecars: [], issues: [],
}

const candidate = {
  id: 'canonical-ID', kind: 'canonical' as const, title: 'Song', artists: ['Becko'],
  duration: 181_000, version: 'original', album: 'Album', evidence: 'mbid' as const,
}

describe('local audio matching', () => {
  it('needs a strong verified identity for a unique bilingual match', () => {
    expect(classifyLocalAudio(row, [candidate]).state).toBe('unique')
    expect(classifyLocalAudio(row, [{ ...candidate, evidence: 'catalog' }]).state).toBe('ambiguous')
  })
  it('does not merge same-name artists or repeated versions', () => {
    const distinct = { ...candidate, id: 'another-Becko', evidence: 'catalog' as const }
    expect(classifyLocalAudio(row, [distinct, { ...distinct, id: 'third-Becko' }]).state).toBe('ambiguous')
    expect(classifyLocalAudio(row, [{ ...candidate, artists: ['Another Artist'] }]).state).toBe('conflict')
    expect(classifyLocalAudio(row, [{ ...candidate, title: 'Song (Live)', version: 'live' }]).state).toBe('conflict')
    expect(classifyLocalAudio(row, [{ ...candidate, duration: 198_000 }]).state).toBe('conflict')
  })
  it('distinguishes byte duplicates, digest conflicts, and insufficient tags', () => {
    const digest = { ...candidate, evidence: 'digest' as const }
    expect(classifyLocalAudio(row, [digest]).state).toBe('duplicate')
    expect(classifyLocalAudio({ ...row, issues: ['duplicate'] }, []).state).toBe('duplicate')
    expect(classifyLocalAudio({ ...row, tags: null }, []).state).toBe('insufficient')
    expect(classifyLocalAudio({ ...row, tags: null }, [digest]).state).toBe('duplicate')
    expect(classifyLocalAudio(row, [digest, { ...digest, id: 'conflicting-identity' }]).state).toBe('conflict')
    expect(classifyLocalAudio(row, []).state).toBe('unknown')
    expect(classifyLocalAudio(row, [], true).state).toBe('pending')
  })
})
