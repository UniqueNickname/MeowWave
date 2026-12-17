import type { CatalogTrack } from '../src/shared/platform'
import type { ImportLookupRow } from '../src/widgets/import-panel/model/importJobTypes'
import type { MissingChoice } from '../src/widgets/import-panel/model/missingLookup'
import { expect, it } from 'vitest'
import { suggestedChoice, suggestedLocalChoice } from '../src/widgets/import-panel/model/importJobChoices'

const item = { line_id: 'a', title: '残響散歌', artists: ['Aimer'] }
const choice: MissingChoice = { kind: 'discovery', id: '101', title: item.title, artists: item.artists, album: item.title, length: 184000 }
function row(choices: MissingChoice[], extra: Partial<ImportLookupRow> = {}): ImportLookupRow {
  return { choices, partial: false, searchedAudioProviders: [], rejectedAudioIds: [], ...extra }
}

it('prefers the source album over live recordings and grouped equivalent metadata', () => {
  expect(suggestedChoice(row([
    choice, { ...choice, id: '102' },
    { ...choice, id: '103', album: 'Live Tour', length: 225000 },
    { ...choice, id: '104', album: 'Collection' },
  ]), item, item.title)?.id).toBe('101')
})

it('does not silently choose uncertain matches or retry failed preparations', () => {
  expect(suggestedChoice(row([choice]), item)).toBeUndefined()
  expect(suggestedChoice(row([choice]), item, 'Different album')).toBeUndefined()
  expect(suggestedChoice(row([choice, { ...choice, id: '102', length: 187000 }]), item, item.title)).toBeUndefined()
  expect(suggestedChoice(row([{ ...choice, versionHint: 'live' }]), item, item.title)).toBeUndefined()
  expect(suggestedChoice(row([choice], { partial: true }), item, item.title)).toBeUndefined()
  expect(suggestedChoice(row([choice], { failed: true }), item, item.title)).toBeUndefined()
  expect(suggestedChoice(row([choice]), { ...item, duration_ms: 200000 }, item.title)).toBeUndefined()
  expect(suggestedChoice(row([choice]), { ...item, duration_ms: 184000 })?.id).toBe('101')
})

it('selects a unique compatible local recording of the requested album, not a live version', () => {
  const track: CatalogTrack = {
    id: 'original', title: item.title, artists: [{ id: 'artist', name: 'Aimer' }],
    version_kind: 'unknown', duration_ms: 184000, metadata: { album_title: item.title, revision: 1, status: 'catalog' },
  }
  const other: CatalogTrack = { ...track, id: 'other', metadata: { ...track.metadata!, album_title: 'Other album' } }
  expect(suggestedLocalChoice(item, [track, other], item.title)).toBe('original')
  expect(suggestedLocalChoice(item, [track, { ...track, id: 'duplicate' }], item.title)).toBeUndefined()
  expect(suggestedLocalChoice(item, [{ ...track, version_kind: 'live' }], item.title)).toBeUndefined()
  expect(suggestedLocalChoice(item, [track])).toBeUndefined()
})

it('does not auto-select a metadata candidate for a typed but unresolved track ID', () => {
  const track: CatalogTrack = {
    id: 'original', title: item.title, artists: [{ id: 'artist', name: 'Aimer' }],
    version_kind: 'original', duration_ms: 184000, metadata: { album_title: item.title, revision: 1, status: 'catalog' },
  }
  for (const identity of [{ provider_ref: 'spotify:track:1n1y2kFPISpF9WGD3JaFo5' }, { isrc: 'USABC2600001' }]) {
    expect(suggestedChoice(row([choice]), { ...item, ...identity }, item.title)).toBeUndefined()
    expect(suggestedLocalChoice({ ...item, ...identity }, [track], item.title)).toBeUndefined()
  }
})
