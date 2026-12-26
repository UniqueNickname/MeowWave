import type { ScanRow } from '../src/shared/platform'
import { describe, expect, it, vi } from 'vitest'
import { logCandidates } from '../src/widgets/import-panel/model/localAudioDiagnostics'
import { classifyLocalAudio, strictAudioMatch, strictAudioReasons } from '../src/widgets/import-panel/model/localAudioMatching'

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
  it('recognizes the same featured credit stored in a title or separate artist tags, but not a solo or different guest', () => {
    const featured = { ...row, tags: { ...row.tags!, title: 'Song (feat. Guest)', artists: ['Becko'] } }
    const collaboration = { ...candidate, artists: ['Becko', 'Guest'] }
    expect(strictAudioMatch(featured, collaboration)).toBe(true)
    expect(strictAudioMatch(featured, candidate)).toBe(false)
    expect(strictAudioMatch(featured, { ...collaboration, artists: ['Becko', 'Another guest'] })).toBe(false)
    expect(strictAudioMatch({ ...featured, tags: { ...featured.tags, title: 'Song', artists: ['Becko; Guest'] } }, collaboration)).toBe(true)
    expect(strictAudioMatch(featured, { ...collaboration, title: 'Song (Acoustic)' })).toBe(false)
  })

  it('reports independently observed title, credit, version, duration and album differences without changing matching', () => {
    const tagged = { ...row, tags: { ...row.tags!, title: 'Fixture (P3R Version)', artists: ['English Artist'] } }
    const localized = { ...candidate, title: 'Fixture (P3R ver.)', artists: ['日本語'], duration: 180_000 }
    expect(strictAudioReasons(tagged, localized)).toEqual(['CREDIT_MISMATCH'])
    expect(strictAudioMatch(tagged, localized)).toBe(false)
    expect(strictAudioReasons(tagged, { ...localized, title: 'Fixture (Live)', version: 'live', duration: 200_000, album: 'Other' })).toEqual([
      'TITLE_MISMATCH', 'CREDIT_MISMATCH', 'VERSION_MISMATCH', 'DURATION_MISMATCH', 'ALBUM_KEY_DIFFERENT',
    ])
    expect(strictAudioReasons(row, candidate)).toEqual([])
  })

  it('normalizes edition qualifier spelling but never drops the actual version', () => {
    const tagged = { ...row, tags: { ...row.tags!, title: 'Fixture (P3R Version)' } }
    expect(strictAudioMatch(tagged, { ...candidate, title: 'Fixture (P3R ver.)' })).toBe(true)
    expect(strictAudioMatch(tagged, { ...candidate, title: 'Fixture' })).toBe(false)
    expect(strictAudioMatch(tagged, { ...candidate, title: 'Fixture (P4 Version)' })).toBe(false)
    expect(strictAudioMatch(tagged, { ...candidate, title: 'Fixture (Opening Movie Version)' })).toBe(false)
    const instrumental = { ...row, tags: { ...row.tags!, title: 'Fixture -Reload - (Instrumental)' } }
    expect(strictAudioMatch(instrumental, { ...candidate, title: 'Fixture -Reload- - Instrumental' })).toBe(true)
    expect(strictAudioMatch(instrumental, { ...candidate, title: 'Fixture -Reload-' })).toBe(false)
    const opening = { ...row, tags: { ...row.tags!, title: 'Fixture (Opening Movie Version)' } }
    expect(strictAudioMatch(opening, { ...candidate, title: 'Fixture -Opening Movie Version-' })).toBe(true)
  })

  it('reports the closest mismatch in an album without changing counts or decisions', () => {
    const log = vi.fn()
    const unrelated = { ...candidate, title: 'Unrelated', artists: ['Other'], duration: 80_000 }
    const nearest = { ...candidate, title: 'Song', artists: ['Other'], duration: 180_000 }
    logCandidates(log, row, 'album', [unrelated, nearest])
    expect(log).toHaveBeenCalledWith('album', 'CREDIT_MISMATCH', 2, nearest)
    expect(log).toHaveBeenCalledWith('album', 'TITLE_MISMATCH', 1, unrelated)
  })

  it('matches only complete one-to-one verified canonical artist aliases', () => {
    const tagged = { ...row, tags: { ...row.tags!, artists: ['English Artist; Guest'] } }
    const localized = { ...candidate, artists: ['日本語', 'Guest'],
      credit_aliases: [{ name: '日本語', aliases: ['English Artist'] }] }
    expect(strictAudioMatch(tagged, localized)).toBe(true)
    expect(classifyLocalAudio(tagged, [{ ...localized, evidence: 'digest' }]).state).toBe('duplicate')
    expect(strictAudioMatch(tagged, { ...localized, credit_aliases: [] })).toBe(false)
    expect(strictAudioMatch(tagged, { ...localized, credit_aliases: [...localized.credit_aliases, { name: '日本語', aliases: ['Other Artist'] }] })).toBe(false)
    expect(strictAudioMatch(tagged, { ...localized, artists: ['日本語', 'Other Guest'] })).toBe(false)
    expect(strictAudioMatch({ ...tagged, tags: { ...tagged.tags, artists: ['English Artist'] } }, localized)).toBe(false)
    expect(strictAudioMatch(tagged, { ...localized, credit_aliases: [...localized.credit_aliases, { name: 'Guest', aliases: ['English Artist'] }] })).toBe(false)
  })

  it('groups duplicate credit labels only through the same confirmed canonical identity', () => {
    const tagged = { ...row, tags: { ...row.tags!, artists: ['English Artist; Guest'] } }
    const first = { name: '日本語', aliases: ['English Artist'], canonical_id: 'verified-artist' }
    const verified = { ...candidate, artists: ['日本語', 'English Artist', 'Guest'], credit_aliases: [first,
      { name: 'English Artist', aliases: [], canonical_id: 'verified-artist' }] }
    expect(strictAudioMatch(tagged, verified)).toBe(true)
    expect(strictAudioMatch(tagged, { ...verified, credit_aliases: [...verified.credit_aliases, first] })).toBe(true)
    expect(strictAudioMatch(tagged, { ...verified, credit_aliases: [first, { name: 'English Artist', aliases: [], canonical_id: 'other-artist' }] })).toBe(false)
    expect(strictAudioMatch(tagged, { ...verified, artists: [...verified.artists, 'Another'] })).toBe(false)
    expect(strictAudioMatch(tagged, { ...verified, credit_aliases: [first, { ...first, aliases: [], canonical_id: 'other-artist' }] })).toBe(false)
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
