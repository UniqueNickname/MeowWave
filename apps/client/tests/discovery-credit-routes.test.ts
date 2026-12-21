import { expect, it } from 'vitest'
import { discoveryCreditDestinations } from '../src/entities/playback-queue'

it('routes verified credits to the canonical page without merging unrelated namesakes', () => {
  const artists = [
    { id: '1', name: 'Becko', artwork: null },
    { id: 'mc-b-2', name: 'Becko', artwork: null },
    { id: 'ne-b-3', name: 'Becko', artwork: null },
  ]
  expect(discoveryCreditDestinations(artists, { 1: 'root', 'mc-b-2': 'root' })).toEqual([
    { kind: 'artist', id: 'root', title: 'Becko' },
    { kind: 'discovery', scope: 'artist', id: 'ne-b-3', title: 'Becko', artwork: null },
  ])
})
