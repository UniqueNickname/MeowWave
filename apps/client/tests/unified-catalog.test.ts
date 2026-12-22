import type { CatalogTrack, DiscoveryAlbum, DiscoveryResult, DiscoveryTrack, MetadataCandidate } from '../src/shared/platform'
import { invoke } from '@tauri-apps/api/core'
import { expect, it, vi } from 'vitest'
import { matchesLocalRecording } from '../src/features/discover-music/model/recordingIdentity'
import { canonicalLocalArtists, discographyEvidenceAlbums, officialMetadataReleases, uniqueLocalReleaseCards, unmatchedDiscoveryAlbums, unmatchedDiscoveryArtists, unmatchedMetadataReleases, unmatchedMetadataTracks } from '../src/features/discover-music/model/unifiedCatalog'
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

it('uses release groups and verified transliterations to avoid repeated discography cards', () => {
  const group = { 'id': 'same-group', 'primary-type': 'Single' }
  const localized = { ...release, title: 'ミラージュ', 'release-group': group }
  const alias = { ...release, id: 'translated-edition', status: 'Pseudo-Release', 'release-group': group }
  const alternate = { ...localized, id: 'physical-edition' }
  const items = [{ ...original, releases: [localized, alias, alternate] }]
  expect(unmatchedMetadataReleases(items, [], [album], true)).toEqual([])
  expect(unmatchedMetadataReleases(items, [], [], true).map(item => item.id)).toEqual([localized.id])
})

it('omits undated copies on an artist page only when the single has one plausible match', () => {
  const undated: MetadataCandidate = { ...original, releases: [{
    ...release, date: null, 'release-group': { 'id': 'undated', 'primary-type': 'Single' },
  }] }
  expect(unmatchedMetadataReleases([undated], [], [album], true)).toHaveLength(0)
  expect(unmatchedMetadataReleases([undated], [], [album, { ...album, id: '457', release_date: '2025-08-04' }], true)).toHaveLength(1)
})

it('matches a conflicting release date through the edition’s full track list and keeps other formats', () => {
  const ep = { ...album, id: '458', release_type: 'ep' }
  const mbEp = { ...release, id: 'ep', date: '2025-07-14', 'release-group': { 'id': 'ep-group', 'primary-type': 'EP' } }
  const mbSingle = { ...release, date: '2025-07-03', 'release-group': { 'id': 'single-group', 'primary-type': 'Single' } }
  const secondTrack = { ...track, id: '791', title: 'Second song', duration_ms: 125000 }
  const candidates = [
    { ...original, releases: [mbEp, mbSingle] },
    { ...original, id: 'second-song', title: secondTrack.title, length: secondTrack.duration_ms, releases: [mbEp] },
  ]
  expect(discographyEvidenceAlbums(candidates, [ep, album])).toEqual([ep, album])
  expect(unmatchedMetadataReleases(candidates, [], [ep, album], true, { [ep.id]: [track], [album.id]: [track] })
    .map(item => item.id)).toEqual([mbEp.id])
  expect(unmatchedMetadataReleases(candidates, [], [ep, album], true, { [ep.id]: [track, secondTrack], [album.id]: [track] })).toEqual([])
})

it('merges all catalog result categories across pages without losing pagination or partial status', () => {
  const previous: DiscoveryResult = { artists: [artist], albums: [album], tracks: [track], partial: true, next_offset: 25, manual_release_merge_ids: { old: 'first' }, manual_release_merges: [{ release_ids: ['first', 'old'], retained_title_release_id: 'first', revision: 1 }] }
  const secondArtist = { id: '222', name: 'Another artist', artwork: null }
  const secondAlbum: DiscoveryAlbum = { ...album, id: '333', artist: secondArtist }
  const secondTrack: DiscoveryTrack = { ...track, id: '444', artist: secondArtist, album: secondAlbum }
  const next: DiscoveryResult = {
    artists: [{ ...artist, name: 'Updated artist' }, secondArtist],
    albums: [secondAlbum], tracks: [track, secondTrack], partial: false, next_offset: 50, manual_release_merge_ids: { new: 'second' },
  }
  const merged = mergeDiscoveryPages(previous, next)
  expect(merged.artists.map(item => item.name)).toEqual(['Updated artist', 'Another artist'])
  expect(merged.albums.map(item => item.id)).toEqual([album.id, secondAlbum.id])
  expect(merged.tracks.map(item => item.id)).toEqual([track.id, secondTrack.id])
  expect(merged.partial).toBe(true)
  expect(merged.next_offset).toBe(50)
  expect(merged.manual_release_merge_ids).toEqual({ old: 'first', new: 'second' })
  expect(merged.manual_release_merges).toEqual(previous.manual_release_merges)
})

it('keeps name-only MusicBrainz releases out of the discography of an identified artist', async () => {
  const fallback = vi.mocked(invoke).getMockImplementation()!
  const primary = { id: 'identified-artist', name: 'Twin Signal' }
  const otherCredit = [{ name: 'TWIN SIGNAL', artist: { id: 'other-artist-id', name: 'TWIN SIGNAL' } }]
  const foreign = {
    ...original, title: 'Unrelated song',
    'artist-credit': otherCredit,
    releases: [{ ...release, title: 'Unrelated single', 'artist-credit': otherCredit }],
  }
  const owned = { id: 'owned-release', title: 'Confirmed single', artists: [primary], type: 'single' }
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === 'catalog_page') {
      const view = (args as { view: { kind: string; id?: string } }).view
      const items = view.kind === 'search' ? [{ kind: 'artist', artist: primary }]
        : view.id === primary.id ? [{ kind: 'release', release: owned }] : []
      return { items, next_cursor: null }
    }
    if (command === 'metadata_search') return { data: { recordings: [foreign], count: 1 }, stale: false }
    return fallback(command, args)
  })
  await signIn()
  enter('#catalog-query', primary.name)
  submit('#catalog-search')
  await vi.waitFor(() => {
    const card = [...mount.querySelectorAll('button')].find(button => button.textContent?.trim() === primary.name)
    expect(card).toBeDefined()
    // The text search already waited for MusicBrainz. Only the identified
    // artist page must not issue another search by display name.
    vi.mocked(invoke).mockClear()
    card!.click()
  })
  await vi.waitFor(() => expect(mount.textContent).toContain(owned.title))
  expect(mount.textContent).not.toContain('Unrelated single')
  expect(invoke).not.toHaveBeenCalledWith('metadata_search', expect.anything())
})

it('keeps the first proven artist through pagination and suppresses an exact local counterpart', () => {
  const first: DiscoveryResult = { artists: [artist], tracks: [], albums: [], partial: false, next_offset: 25 }
  const same = { id: 'mc-b-90', name: artist.name, artwork: null }
  const different = { id: 'mc-b-91', name: artist.name, artwork: null }
  const next: DiscoveryResult = {
    ...first,
    artists: [same, different],
    next_offset: null,
    canonical_artists: { [artist.id]: 'one-root', [same.id]: 'one-root' },
  }
  const merged = mergeDiscoveryPages(first, next)
  expect(merged.artists.map(item => item.id)).toEqual([artist.id, different.id])
  expect(unmatchedDiscoveryArtists(merged.artists, [{ id: 'one-root', name: artist.name }], merged.canonical_artists))
    .toEqual([different])
})


it('uses fresh confirmed roots even when the local search returned old artist IDs', () => {
  const confirmed = { '330': 'root', 'mc-b-42': 'root' }
  const entry = { kind: 'artist' as const, artist: { id: 'old-local', name: 'Aikko', discovery_id: '330' } }
  const second = { kind: 'artist' as const, artist: { id: 'root', name: 'aikko', discovery_id: 'mc-b-42' } }
  const independent = { kind: 'artist' as const, artist: { id: 'other-local', name: 'Aikko', discovery_id: 'mc-b-43' } }
  expect(canonicalLocalArtists([entry, second, independent], confirmed)).toEqual([second, independent])
  expect(canonicalLocalArtists([entry], confirmed)[0]?.artist.id).toBe('root')
  expect(unmatchedDiscoveryArtists([
    { id: 'mc-b-42', name: 'aikko', artwork: null }, { id: 'mc-b-99', name: 'Aikko', artwork: null },
  ], [entry.artist], confirmed)).toEqual([{ id: 'mc-b-99', name: 'Aikko', artwork: null }])
})

it('prefers the saved release card when the server groups its online counterpart', () => {
  const aliases = { 'mc-a-41': album.id, 'ne-a-44': album.id }
  const saved = { kind: 'release' as const, release: { id: 'saved', discovery_id: 'mc-a-41', title: album.title, artists: [] } }
  const second = { ...saved, release: { ...saved.release, id: 'second', discovery_id: 'ne-a-44' } }
  const deluxe = { ...album, id: 'mc-a-42', title: 'Mirage (Deluxe)' }
  const local = uniqueLocalReleaseCards([saved, second], aliases)
  expect(local).toEqual([saved])
  expect(unmatchedDiscoveryAlbums([album, deluxe], local.map(entry => entry.release), aliases)).toEqual([deluxe])
})


it('uses the artist page preferred metadata route even if another source is saved locally', () => {
  const preferred = { ...album, id: 'mc-a-41' }
  const saved = { kind: 'release' as const, release: { id: 'saved-deezer', discovery_id: album.id, title: album.title, artists: [] } }
  const aliases = { [album.id]: preferred.id }
  const local = uniqueLocalReleaseCards([saved], aliases, [preferred])
  expect(local).toEqual([])
  expect(unmatchedDiscoveryAlbums([preferred], local.map(entry => entry.release), aliases)).toEqual([preferred])
  expect(uniqueLocalReleaseCards([saved], aliases, [])).toEqual([saved])
})

it('renders the server-chosen title for a saved merged representative in search', () => {
  const preferred = { ...album, id: 'mc-a-41', title: 'English title' }
  const saved = { kind: 'release' as const, release: { id: 'saved', discovery_id: preferred.id, title: '中文标题', artists: [] } }
  const other = { ...saved, release: { ...saved.release, id: 'separate', discovery_id: 'mc-a-99' } }
  const aliases = { [album.id]: preferred.id }
  const local = uniqueLocalReleaseCards([saved, other], aliases, [preferred])
  expect(local[0]?.release.title).toBe('English title')
  expect(local[1]).toEqual(other)
  expect(saved.release.title).toBe('中文标题')
  expect(unmatchedDiscoveryAlbums([preferred], local.map(entry => entry.release), aliases)).toEqual([])
})
