import type { components } from '@meowwave/api-client'
import { describe, expect, it } from 'vitest'
import { effectiveRows, initializeSourceDraft, moveCentralSource, replaceCentralRule, saveSourceDraft } from '../src/pages/settings/model/centralSourcePolicy'

type Policy = components['schemas']['CentralSourcePolicy']
const metadata = { operation: 'metadata', source: 'musicbrainz', enabled: true, priority: 10 } as const
const artwork = { operation: 'artwork', source: 'deezer', enabled: false, priority: 99 } as const
const snapshot: Policy = {
  version: 3,
  registry: [],
  rules: [artwork],
  effective: [metadata, { ...metadata, source: 'deezer' }, artwork],
}

describe('central source policy draft', () => {
  it('stores only the edited operation and preserves existing other rules', () => {
    const draft = initializeSourceDraft(snapshot)
    const moved = moveCentralSource(snapshot, draft, 'metadata', 'deezer', -1)
    expect(effectiveRows(snapshot, moved, 'metadata').map(row => row.source)).toEqual(['deezer', 'musicbrainz'])
    expect(saveSourceDraft(snapshot, moved)).toEqual({ version: 3, rules: [
      artwork,
      { ...metadata, source: 'deezer', priority: 0 },
      { ...metadata, priority: 1 },
    ] })
    expect(saveSourceDraft(snapshot, draft)).toEqual({ version: 3, rules: [artwork] })
  })

  it('does not override the rest of a group when changing one toggle', () => {
    const next = replaceCentralRule(initializeSourceDraft(snapshot), { ...metadata, enabled: false })
    expect(saveSourceDraft(snapshot, next).rules).toEqual([artwork, { ...metadata, enabled: false }])
    expect(effectiveRows(snapshot, next, 'metadata').map(row => row.enabled)).toEqual([false, true])
    expect(effectiveRows(snapshot, next, 'lyrics')).toEqual([])
    expect(moveCentralSource(snapshot, next, 'metadata', 'musicbrainz', -1)).toBe(next)
  })
})

it('keeps server defaults for audio until explicitly enabled, including during reorder', () => {
  const playback = { operation: 'playback', source: 'bandcamp', enabled: false, priority: 100 } as const
  const policy: Policy = { version: 1, registry: [], rules: [], effective: [
    { ...playback, source: 'youtube', enabled: true }, playback, { ...playback, operation: 'download' },
  ] }
  const initial = initializeSourceDraft(policy)
  expect(effectiveRows(policy, initial, 'playback')[1]?.enabled).toBe(false)
  const moved = moveCentralSource(policy, initial, 'playback', 'bandcamp', -1)
  expect(effectiveRows(policy, moved, 'playback')[0]?.enabled).toBe(false)
  const allowed = replaceCentralRule(initial, { ...playback, enabled: true })
  expect(saveSourceDraft(policy, allowed).rules).toEqual([{ ...playback, enabled: true }])
  expect(effectiveRows(policy, allowed, 'download')[0]?.enabled).toBe(false)
})
