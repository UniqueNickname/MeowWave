import type { BlockedProviders } from '../src/widgets/import-panel/model/missingLookup'
import { invoke } from '@tauri-apps/api/core'
import { expect, it, vi } from 'vitest'
import { lookupMissingTrack } from '../src/widgets/import-panel/model/missingLookup'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn(), isTauri: vi.fn(() => true) }))

const input = { line_id: 'one', title: 'Mirage', artists: ['Creepy Nuts'], duration_ms: 140000 }
const artist = { id: '123', name: 'Creepy Nuts', artwork: null }
const track = { id: '456', title: 'Mirage', artist, duration_ms: 140000, explicit: false }

it('searches both metadata catalogs and avoids audio search or writes when a catalog match exists', async () => {
  vi.mocked(invoke).mockReset()
  vi.mocked(invoke).mockImplementation(async (command) => {
    if (command === 'metadata_search') return { stale: false, data: { recordings: [] } }
    if (command === 'catalog_discovery') return { tracks: [track, { ...track, id: '789', artist: { ...artist, name: 'Other' } }], partial: false }
    throw new Error('Unexpected command')
  })
  const result = await lookupMissingTrack(input, undefined, new Set(), () => true)
  expect(result.choices.map(choice => choice.id)).toEqual(['456'])
  expect(vi.mocked(invoke).mock.calls.map(([command]) => command)).toEqual(['metadata_search', 'catalog_discovery'])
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
