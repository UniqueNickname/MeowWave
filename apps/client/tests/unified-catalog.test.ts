import type { CatalogTrack, DiscoveryAlbum, DiscoveryResult, DiscoveryTrack, MetadataCandidate } from '../src/shared/platform'
import { invoke } from '@tauri-apps/api/core'
import { expect, it, vi } from 'vitest'
import { matchesLocalRecording } from '../src/features/discover-music/model/recordingIdentity'
import { officialMetadataReleases, unmatchedMetadataReleases, unmatchedMetadataTracks } from '../src/features/discover-music/model/unifiedCatalog'
import { mergeDiscoveryPages } from '../src/features/discover-music/model/useCatalogDiscovery'
import { enter, mount, signIn, submit } from './support/authHarness'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn(), isTauri: () => true }))

const artist = { id: '123', name: 'Creepy Nuts', artwork: null }
const album: DiscoveryAlbum = { id: '456', title: 'Mirage', artist, artwork: null, release_date: '2025-07-04', release_type: 'single' }
const track: DiscoveryTrack = { id: '789', title: 'Mirage', artist, album, duration_ms: 138573, explicit: false }
const credits = [{ name: artist.name, artist: { id: 'mb-artist', name: artist.name } }]
const release = { id: 'mb-release', title: 'Mirage', status: 'Official', date: '2025-07-04', 'artist-credit': credits, 'release-group': { 'primary-type': 'Single' } }
const original: MetadataCandidate = { id: 'mb-track', title: 'Mirage', length: 140466, disambiguation: '', 'artist-credit': credits, releases: [release] }
const instrumental: MetadataCandidate = { ...original, id: 'mb-instrumental', title: 'Mirage (instrumental)' }
const unrelated: MetadataCandidate = { ...original, id: 'mb-other', 'artist-credit': [{ name: 'Other' }], releases: [{ ...release, id: 'other-release', 'artist-credit': [{ name: 'Other' }] }] }
const local: CatalogTrack = { id: 'canonical', title: 'Mirage', artists: [{ id: 'canonical-artist', name: artist.name }], duration_ms: 138573, version_kind: 'original' }

it('suppresses equivalent results but preserves different artists and versions', () => {
  expect(unmatchedMetadataTracks([original, instrumental, unrelated], [local], [track]).map(item => item.id)).toEqual([instrumental.id, unrelated.id])
  expect(unmatchedMetadataReleases([original, instrumental, unrelated], [], [album]).map(item => item.id)).toEqual(['other-release'])
  expect(officialMetadataReleases([{ ...original, releases: [{ ...release, status: 'Pseudo-Release' }] }])).toEqual([])
})

it('renders local, discovery and MusicBrainz recordings in a single track list without publishing them', async () => {
  const fallback = vi.mocked(invoke).getMockImplementation()!
  const otherTrack = { ...track, id: '790', title: 'Another song' }
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === 'catalog_page') return { items: [{ kind: 'recording', recording: local }], next_cursor: null }
    if (command === 'catalog_discovery') return { artists: [artist], albums: [album], tracks: [track, otherTrack], partial: false, next_offset: null }
    if (command === 'metadata_search') return { data: { recordings: [original, instrumental], count: 2, offset: 0 }, stale: false }
    return fallback(command, args)
  })
  await signIn()
  enter('#catalog-query', 'Creepy Nuts Mirage')
  submit('#catalog-search')
  await vi.waitFor(() => {
    const section = mount.querySelector('#catalog-discovery')!
    expect(section.textContent).toContain(instrumental.title)
    const lists = [...section.querySelectorAll('ul')].filter(list => list.textContent?.includes(instrumental.title))
    expect(lists).toHaveLength(1)
    expect(lists[0]?.querySelectorAll('li')).toHaveLength(3)
    expect(lists[0]?.textContent).toContain(otherTrack.title)
  })
  expect(invoke).not.toHaveBeenCalledWith('metadata_import_release', expect.anything())
  expect(invoke).not.toHaveBeenCalledWith('search_music', expect.anything())
})

it('keeps distinct credits and disambiguated recordings visible rather than hiding them by title alone', () => {
  const guest = { id: 'guest', name: 'Guest', artwork: null }
  const duet: CatalogTrack = { ...local, artists: [...local.artists, { id: guest.id, name: guest.name }] }
  expect(matchesLocalRecording(track, duet)).toBe(false)
  expect(matchesLocalRecording({ ...track, contributors: [guest] }, duet)).toBe(true)
  expect(matchesLocalRecording({ ...track, contributors: [guest] }, local)).toBe(false)
  const live = { ...original, id: 'mb-live', disambiguation: 'live recording' }
  expect(unmatchedMetadataTracks([live], [local], [track])).toEqual([live])
})

it('uses verified recording aliases without hiding different durations, versions or credits', () => {
  const localized: MetadataCandidate = {
    ...original, title: 'ミラージュ', 'artist-credit': [{ name: 'クリーピーナッツ' }],
  }
  const aliased: DiscoveryTrack = {
    ...track, search_aliases: [{ title: localized.title, artist: 'クリーピーナッツ' }],
  }
  expect(unmatchedMetadataTracks([localized], [], [aliased])).toEqual([])
  expect(unmatchedMetadataTracks([localized], [], [track])).toEqual([localized])
  expect(unmatchedMetadataTracks([localized], [], [{ ...aliased, duration_ms: 90000 }])).toEqual([localized])
  const live = { ...localized, disambiguation: 'live' }
  expect(unmatchedMetadataTracks([live], [], [aliased])).toEqual([live])
  const duet = { ...aliased, contributors: [{ id: 'guest', name: 'Guest', artwork: null }] }
  expect(unmatchedMetadataTracks([localized], [], [duet])).toEqual([localized])
})

it('preserves release editions when a date or type is uncertain', () => {
  const groupDateOnly: MetadataCandidate = {
    ...original, releases: [{ ...release, date: null, 'release-group': { 'primary-type': 'Single', 'first-release-date': album.release_date } }],
  }
  expect(unmatchedMetadataReleases([groupDateOnly], [], [album])).toHaveLength(1)
  expect(unmatchedMetadataReleases([original], [], [{ ...album, release_type: undefined }])).toHaveLength(1)
  expect(unmatchedMetadataReleases([original], [], [{ ...album, release_date: '2025' }])).toHaveLength(1)
  expect(unmatchedMetadataReleases([original], [], [album])).toHaveLength(0)
})

it('merges all catalog result categories across pages without losing pagination or partial status', () => {
  const previous: DiscoveryResult = { artists: [artist], albums: [album], tracks: [track], partial: true, next_offset: 25 }
  const secondArtist = { id: '222', name: 'Another artist', artwork: null }
  const secondAlbum: DiscoveryAlbum = { ...album, id: '333', artist: secondArtist }
  const secondTrack: DiscoveryTrack = { ...track, id: '444', artist: secondArtist, album: secondAlbum }
  const next: DiscoveryResult = {
    artists: [{ ...artist, name: 'Updated artist' }, secondArtist],
    albums: [secondAlbum], tracks: [track, secondTrack], partial: false, next_offset: 50,
  }
  const merged = mergeDiscoveryPages(previous, next)
  expect(merged.artists.map(item => item.name)).toEqual(['Updated artist', 'Another artist'])
  expect(merged.albums.map(item => item.id)).toEqual([album.id, secondAlbum.id])
  expect(merged.tracks.map(item => item.id)).toEqual([track.id, secondTrack.id])
  expect(merged.partial).toBe(true)
  expect(merged.next_offset).toBe(50)
})
