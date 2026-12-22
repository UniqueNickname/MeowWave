import type { DiscoveryResult } from '../src/shared/platform'
import { expect, it } from 'vitest'
import { artistReleaseGroups, guestReleaseIds } from '../src/features/discover-music/model/artistReleaseGroups'

it('keeps an own release in the main section even when the preferred card has a guest credit', () => {
  const own = { id: '11', name: 'HOYO-MiX', artwork: null }
  const guest = { id: 'ne-b-40', name: 'Studio', artwork: null }
  const preferred = { id: 'ne-a-21', title: 'Triple Threat', artist: guest, artwork: null, release_type: 'single' }
  const actualGuest = { id: 'ne-a-22', title: 'Guest appearance', artist: guest, artwork: null, release_type: 'single' }
  const result: DiscoveryResult = {
    artists: [own], albums: [preferred, actualGuest], partial: false, next_offset: null,
    canonical_artists: { '11': 'root', 'ne-b-22': 'root' },
    release_card_aliases: { '123': preferred.id },
    manual_release_merge_ids: { '123': '123', [actualGuest.id]: actualGuest.id },
    tracks: [preferred, actualGuest].map((album, index) => ({
      id: `ne-t-${index + 100}`, title: album.title, artist: guest,
      contributors: [{ id: 'ne-b-22', name: 'HOYO-MiX', artwork: null }], album, duration_ms: 180000, explicit: false,
    })),
  }
  const guests = guestReleaseIds(result, 'root')
  expect([...guests]).toEqual([actualGuest.id])
  const groups = artistReleaseGroups(result.albums.map(album => ({ id: album.id, type: album.release_type })), guests)
  expect(groups.find(group => group.label === 'artistSingles')?.items.map(item => item.id)).toEqual([preferred.id])
  expect(groups.find(group => group.label === 'artistGuestReleases')?.items.map(item => item.id)).toEqual([actualGuest.id])
})
