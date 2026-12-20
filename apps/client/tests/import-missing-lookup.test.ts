import { invoke } from '@tauri-apps/api/core'
import { beforeEach, expect, it, vi } from 'vitest'
import { groupMissingChoices, lookupMissingTrack } from '../src/widgets/import-panel/model/missingLookup'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn(), isTauri: vi.fn(() => true) }))

const input = { line_id: 'one', title: 'Mirage', artists: ['Creepy Nuts'], duration_ms: 140000 }
const artist = { id: '123', name: 'Creepy Nuts', artwork: null }
const track = { id: 'mc-t-456', title: 'Mirage', artist, duration_ms: 140000, explicit: false, album: { id: 'mc-a-111', title: 'Album' } }

beforeEach(() => { vi.mocked(invoke).mockReset() })

it('uses only Monochrome for a match and no-match even though other cached and audio data exist', async () => {
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    expect(command).toBe('import_metadata_lookup')
    if (!args) return { providers: ['monochrome'] }
    expect(('provider' in args && args.provider)).toBe('monochrome')
    return { tracks: 'title' in args && args.title === input.title ? [track] : [], partial: false }
  })
  expect((await lookupMissingTrack(input, undefined, new Map(), () => true)).choices.map(choice => choice.id)).toEqual(['mc-t-456'])
  expect(await lookupMissingTrack({ ...input, title: 'Unknown' }, undefined, new Map(), () => true)).toEqual({ choices: [], partial: false, answered: true, disabled: false })
})

it('does not query adapters when the configured policy is empty', async () => {
  vi.mocked(invoke).mockResolvedValue({ providers: [] })
  expect(await lookupMissingTrack(input, undefined, new Map(), () => true)).toEqual({ choices: [], partial: false, answered: false, disabled: true })
  expect(invoke).toHaveBeenCalledExactlyOnceWith('import_metadata_lookup')
})

it('uses live priorities, keeps partial results, and does not block the other provider during Retry-After', async () => {
  let order = ['monochrome', 'deezer']
  vi.mocked(invoke).mockImplementation(async (_command, args) => {
    if (!args) return { providers: order }
    return { tracks: [{ ...track, id: ('provider' in args && args.provider) === 'monochrome' ? 'mc-t-456' : '123' }], partial: true }
  })
  const lookup = () => lookupMissingTrack(input, 'Album', new Map(), () => true)
  let state = await lookup()
  expect(state.partial).toBe(true)
  expect(state.choices.map(c => c.id)).toEqual(['mc-t-456', '123'])
  expect(groupMissingChoices(state.choices)[0]?.choice.id).toBe('mc-t-456')
  order = ['deezer', 'monochrome']
  state = await lookup()
  expect(state.choices.map(c => c.id)).toEqual(['123', 'mc-t-456'])
  vi.mocked(invoke).mockImplementation(async (_command, args) => {
    if (!args) return { providers: order }
    if (('provider' in args && args.provider) === 'deezer') throw Object.assign(new Error('Rate limited'), { retry_after_seconds: 90 })
    return { tracks: [track] }
  })
  const cooldowns = new Map()
  vi.mocked(invoke).mockClear()
  for (let row = 0; row < 2; row++)
    expect((await lookupMissingTrack(input, undefined, cooldowns, () => true)).choices[0]?.id).toBe('mc-t-456')
  expect(vi.mocked(invoke).mock.calls.filter(([, args]) => (args && 'provider' in args && args.provider) === 'deezer')).toHaveLength(1)
  expect(vi.mocked(invoke).mock.calls.filter(([, args]) => (args && 'provider' in args && args.provider) === 'monochrome')).toHaveLength(2)
})

it('does not expose an in-flight result after its provider was disabled', async () => {
  let active = true
  vi.mocked(invoke).mockImplementation(async (_command, args) => {
    if (!args) return { providers: active ? ['monochrome'] : [] }
    active = false
    return { tracks: [track] }
  })
  expect(await lookupMissingTrack(input, undefined, new Map(), () => true)).toEqual({ choices: [], partial: false, answered: false, disabled: true })
})

it('recovers after one timeout and one plan failure in 850 rows with Monochrome as the only source', async () => {
  let called = 0
  let planCalls = 0
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    expect(command).toBe('import_metadata_lookup')
    if (!args) {
      if (++planCalls === 1) throw new Error('Plan temporarily unavailable')
      return { providers: ['monochrome'] }
    }
    expect(('provider' in args && args.provider)).toBe('monochrome')
    if (++called === 1) throw new Error('Timed out')
    return { tracks: [track] }
  })
  const cooldowns = new Map()
  for (let row = 0; row < 850; row++) {
    const result = await lookupMissingTrack({ ...input, line_id: String(row) }, undefined, cooldowns, () => true)
    expect(result.partial).toBe(row < 2)
    expect(result.choices.length).toBe(Number(row >= 2))
  }
  expect(called).toBe(849)
})
