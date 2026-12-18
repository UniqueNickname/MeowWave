import type { DiscoveryDestination } from '../src/shared/platform'
import { beforeEach, expect, it } from 'vitest'
import { readOfflineArtistLink, writeOfflineArtistLink } from '../src/pages/workspace/model/offlineArtistLinks'

const artist: DiscoveryDestination = { kind: 'discovery', scope: 'artist', id: '42', title: 'Same Name' }
const id = 'AAAAAAAAAAAAAAAAAAAAA1'

beforeEach(() => localStorage.clear())

it('uses the chosen exact ID in the current profile, not a matching artist name', () => {
  expect(writeOfflineArtistLink('profile-A', artist, id)).toBe(true)
  expect(readOfflineArtistLink('profile-A', { ...artist, title: 'Renamed' })).toBe(id)
  expect(readOfflineArtistLink('profile-B', artist)).toBeUndefined()
  expect(readOfflineArtistLink('profile-A', { ...artist, id: '43' })).toBeUndefined()
  expect(writeOfflineArtistLink('profile-A', artist, 'same name')).toBe(false)
  expect(writeOfflineArtistLink('profile-A', { ...artist, scope: 'release' }, id)).toBe(false)
  expect(writeOfflineArtistLink('profile-A', artist)).toBe(true)
  expect(readOfflineArtistLink('profile-A', artist)).toBeUndefined()
})
