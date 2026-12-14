import type { MusicSearchProvider } from '../src/shared/platform'
import type { BlockedProviders, MissingChoice } from '../src/widgets/import-panel/model/missingLookup'
import { invoke } from '@tauri-apps/api/core'
import { expect, it, vi } from 'vitest'
import { groupMissingChoices, lookupMissingTrack } from '../src/widgets/import-panel/model/missingLookup'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn(), isTauri: vi.fn(() => true) }))

const input = { line_id: 'one', title: 'Mirage', artists: ['Creepy Nuts'], duration_ms: 140000 }
const artist = { id: '123', name: 'Creepy Nuts', artwork: null }
const track = { id: '456', title: 'Mirage', artist, duration_ms: 140000, explicit: false }

it('stops at a sufficient Deezer match without querying MusicBrainz or audio providers', async () => {
  vi.mocked(invoke).mockReset()
  vi.mocked(invoke).mockImplementation(async (command) => {
    if (command === 'metadata_search') return { stale: false, data: { recordings: [] } }
    if (command === 'catalog_discovery') return { tracks: [track, { ...track, id: '789', artist: { ...artist, name: 'Other' } }], partial: false }
    throw new Error('Unexpected command')
  })
  const result = await lookupMissingTrack(input, undefined, new Set(), () => true)
  expect(result.choices.map(choice => choice.id)).toEqual(['456'])
  expect(vi.mocked(invoke).mock.calls.map(([command]) => command)).toEqual(['catalog_discovery'])
})

it('skips unavailable providers across rows and uses exact credited audio as fallback', async () => {
  vi.mocked(invoke).mockReset()
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === 'metadata_search') throw new Error('Unavailable')
    if (command === 'catalog_discovery') return { tracks: [], partial: false }
    if (command === 'search_music' && args && 'provider' in args) {
      if (args.provider === 'soundcloud') return []
      return [
        { provider: 'youtube', external_id: 'abcdefghijk', title: 'Mirage', artists: ['Creepy Nuts'], duration_ms: 140000 },
        { provider: 'youtube', external_id: 'ABCDEFGHIJK', title: 'Mirage (Cover)', artists: ['Creepy Nuts'], duration_ms: 140000 },
      ]
    }
    throw new Error('Unexpected command')
  })
  const blocked: BlockedProviders = new Set()
  const first = await lookupMissingTrack(input, undefined, blocked, () => true)
  expect(first.partial).toBe(true)
  expect(first.choices.map(choice => choice.id)).toEqual(['youtube:abcdefghijk'])
  await lookupMissingTrack(input, undefined, blocked, () => true)
  expect(vi.mocked(invoke).mock.calls.filter(([command]) => command === 'metadata_search')).toHaveLength(1)
  expect(vi.mocked(invoke).mock.calls.some(([command]) => command === 'publish_external_recording')).toBe(false)
})

it('continues with the next audio provider after an unavailable candidate without repeating metadata search', async () => {
  vi.mocked(invoke).mockReset()
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === 'metadata_search') return { stale: false, data: { recordings: [] } }
    if (command === 'catalog_discovery') return { tracks: [], partial: false }
    if (command === 'search_music' && args && 'provider' in args) {
      if (args.provider === 'soundcloud') return [
        { provider: 'soundcloud', external_id: '123', title: 'Mirage', artists: ['Creepy Nuts'], duration_ms: 140000 },
      ]
      if (args.provider === 'youtube_music') return []
      return [{ provider: 'youtube', external_id: 'abcdefghijk', title: 'Mirage', artists: ['Creepy Nuts'], duration_ms: 140000 }]
    }
    throw new Error('Unexpected command')
  })
  const blocked: BlockedProviders = new Set()
  const searchedAudioProviders = new Set<MusicSearchProvider>()
  const first = await lookupMissingTrack(input, undefined, blocked, () => true, { searchedAudioProviders })
  expect(first.choices.map(choice => choice.id)).toEqual(['soundcloud:123'])
  const next = await lookupMissingTrack(input, undefined, blocked, () => true, { audioOnly: true, searchedAudioProviders })
  expect(next.choices.map(choice => choice.id)).toEqual(['youtube:abcdefghijk'])
  const exhausted = await lookupMissingTrack(input, undefined, blocked, () => true, { audioOnly: true, searchedAudioProviders })
  expect(exhausted.choices).toEqual([])
  expect(vi.mocked(invoke).mock.calls.map(([command]) => command)).toEqual([
    'catalog_discovery', 'metadata_search', 'search_music', 'search_music', 'search_music',
  ])
})

it('does not offer the same rejected YouTube ID from a different search adapter', async () => {
  vi.mocked(invoke).mockReset()
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === 'search_music' && args && 'provider' in args) {
      if (args.provider === 'soundcloud') return []
      return [
        { provider: 'youtube', external_id: 'abcdefghijk', title: 'Mirage', artists: ['Creepy Nuts'], duration_ms: 140000 },
        { provider: 'youtube', external_id: 'ABCDEFGHIJK', title: 'Mirage', artists: ['Creepy Nuts'], duration_ms: 140000 },
      ]
    }
    throw new Error('Unexpected command')
  })
  const result = await lookupMissingTrack(input, undefined, new Set(), () => true, {
    audioOnly: true,
    searchedAudioProviders: new Set(['soundcloud', 'youtube_music']),
    rejectedAudioIds: new Set(['youtube:abcdefghijk']),
  })
  expect(result.choices.map(choice => choice.id)).toEqual(['youtube:ABCDEFGHIJK'])
})

it('keeps alternate editions but hides the same album from a second catalog', async () => {
  vi.mocked(invoke).mockReset()
  vi.mocked(invoke).mockImplementation(async (command) => {
    if (command === 'catalog_discovery') return {
      tracks: [{ ...track, album: { id: 'album', title: 'Single' } }, { ...track, id: '457', album: { id: 'other', title: 'Collection' } }],
      partial: false,
    }
    if (command === 'metadata_search') return {
      stale: false, data: { recordings: [{
        id: 'mb', title: 'Mirage', length: 140000, disambiguation: '',
        'artist-credit': [{ name: 'Creepy Nuts' }],
        releases: [{ id: 'same', title: 'Single', status: 'Official' }, { id: 'different', title: 'Deluxe', status: 'Official' }],
      }] },
    }
    throw new Error('Unexpected command')
  })
  const result = await lookupMissingTrack(input, undefined, new Set(), () => true)
  expect(result.choices.map(choice => choice.id)).toEqual(['456', '457', 'different'])
})


it('groups saved visually equivalent choices without merging different albums or versions', () => {
  const single: MissingChoice = {
    kind: 'discovery', id: '1', title: 'more than words', artists: ['Hitsujibungaku'],
    album: 'more than words', length: 289000,
  }
  const choices: MissingChoice[] = [
    single, { ...single, id: '2', length: 289900 },
    { ...single, id: '3', album: '12 hugs (like butterflies)' },
    { ...single, id: '4', versionHint: 'live' },
    { ...single, id: '5', length: 290000 },
  ]
  const groups = groupMissingChoices(choices, single.album ?? undefined)
  expect(groups.map(group => group.choice.id)).toEqual(['1', '4', '5', '3'])
  expect(groups[0]?.count).toBe(2)
  expect(groups[0]?.matchesAlbum).toBe(true)
  expect(groups[3]?.matchesAlbum).toBe(false)
  expect(choices).toHaveLength(5)
})
