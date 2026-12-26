import type { ScanRow } from '../src/shared/platform'
import { afterEach, expect, it, vi } from 'vitest'
import { albumReviewGroups, applyAudioAlbum } from '../src/widgets/import-panel/model/localAudioAlbumReview'
import { albumAudioCandidates, savedEquivalentCandidate } from '../src/widgets/import-panel/model/localAudioAlbums'
import { strictAudioMatch } from '../src/widgets/import-panel/model/localAudioMatching'

const calls = vi.hoisted(() => ({
  search: vi.fn(), release: vi.fn(), discover: vi.fn(), states: vi.fn(), publish: vi.fn(), plan: vi.fn(), profile: vi.fn(), saved: vi.fn(),
}))
vi.mock('../src/shared/platform', () => ({ readCatalogSearchPage: calls.search, readCatalogPage: calls.release, discoverCatalog: calls.discover, importMetadataPlan: calls.plan, readArtistProfile: calls.profile, readDiscoveryAlbum: calls.saved }))
vi.mock('../src/shared/platform/catalog', () => ({ readDiscoveryTrackStates: calls.states }))
vi.mock('../src/shared/platform/discovery', () => ({ importDiscoveryRecording: calls.publish }))
vi.mock('../src/shared/platform/playbackPriority', () => ({ waitForForegroundPlayback: (current: () => boolean) => Promise.resolve(current()) }))

const album = { id: 'mc-a-1742', title: 'Lords of the Fallen (Original Soundtrack)', artist: { id: 'mc-r-1', name: 'Cris Velasco' }, release_date: '2023' }
const titleOf = (index: number) => index === 0 ? 'Anathema Phase 1' : `Score cue ${index}`
const tracks = Array.from({ length: 36 }, (_, index) => ({
  id: `mc-t-${index + 1}`, title: titleOf(index), album, artist: { name: 'Knut Avenstroup Haugen' }, duration_ms: 223_000 + index * 1000,
}))
const row = (index: number): ScanRow => ({
  name: 'local.mp3', file: { bytes: 900, sha256: 'a'.repeat(64) }, modified_ms: 15,
  tags: {
    title: titleOf(index), album: album.title, artists: ['Knut Avenstroup Haugen, The Budapest Scoring Orchestra and Choir'],
    album_artists: [], composers: [], disc: 1, track: 1, duration_ms: 223_200 + index * 1000, mbid: null, isrc: null, cover: null,
  },
  sidecars: [], issues: [],
})
const draft = { revision: 0, origin: null, decisions: {}, confirmed: null }
const recordingId = '39c95d0c-d122-49a4-b514-befcbab31edd'
function fixture() {
  calls.search.mockResolvedValue({ items: [] })
  calls.states.mockResolvedValue({})
  calls.discover.mockImplementation(({ q, id }) => Promise.resolve(q
    ? { albums: [album], partial: true, tracks: [] }
    : { albums: [{ ...album, id }], tracks: [...tracks, { ...tracks[0], id: 'mc-t-500', title: 'Anathema Phase 1 (Live)' }], partial: false }))
}

afterEach(() => vi.resetAllMocks())

it('finds all 36 tagged tracks from one album lookup, despite an unavailable search provider', async () => {
  fixture()
  const cache = new Map()
  const signal = new AbortController().signal
  const matches = await Promise.all(tracks.map(async (_, index) => [index, {
    state: 'ambiguous' as const, candidates: await albumAudioCandidates(row(index), cache, false, signal),
  }] as const))
  expect(matches.every(([, match], index) => match.candidates.length === 1 && match.candidates[0]?.id === tracks[index]?.id)).toBe(true)
  expect(calls.discover.mock.calls.map(([request]) => request)).toEqual([
    { scope: 'release', q: album.title, offset: 0 },
    { scope: 'release', id: album.id, offset: 0 },
  ])
  expect(calls.publish).not.toHaveBeenCalled()
  const groups = albumReviewGroups(new Map(matches), tracks.map(() => 'ready'), draft)
  expect(groups[0]?.rows).toHaveLength(36)
  expect(await albumAudioCandidates({ ...row(0), tags: { ...row(0).tags!, duration_ms: 232_000 } }, cache, false, signal)).toEqual([])
})

it('uses only an exact provider artist canonical link to prove localized album credits', async () => {
  fixture()
  const track = { ...tracks[0]!, artist: { name: '日本語', id: 'mc-r-1' }, contributors: [{ id: 'mc-r-1', name: '日本語' }, { id: 'mc-r-2', name: 'Guest' }] }
  const local = { ...row(0), tags: { ...row(0).tags!, artists: ['English Artist; Guest'] } }
  calls.profile.mockResolvedValue({ id: recordingId, name: 'English Artist', alias_names: ['日本語'] })
  calls.discover.mockImplementation(({ q }) => Promise.resolve(q
    ? { albums: [album], partial: false }
    : { albums: [album], tracks: [track], partial: false, canonical_artists: { 'mc-r-1': recordingId } }))
  const [candidate] = await albumAudioCandidates(local, new Map(), false, new AbortController().signal)
  expect(candidate?.id).toBe(track.id)
  expect(strictAudioMatch(local, candidate!)).toBe(true)
  expect(calls.profile).toHaveBeenCalledExactlyOnceWith(recordingId, false, true)
  calls.profile.mockResolvedValue({ id: 'unrelated', name: 'English Artist', alias_names: ['日本語'] })
  const [unproven] = await albumAudioCandidates(local, new Map(), false, new AbortController().signal)
  expect(strictAudioMatch(local, unproven!)).toBe(false)
})

it('reopens a hidden saved provider edition only through an exact verified release alias', async () => {
  fixture()
  calls.plan.mockResolvedValue(['monochrome', 'deezer', 'netease'])
  const saved = { ...album, id: '550065052' }
  const unrelated = { ...album, id: 'ne-a-777' }
  const local = { ...row(0), tags: { ...row(0).tags!, artists: ['Knut Avenstroup Haugen'] } }
  calls.saved.mockImplementation(id => Promise.resolve({ active: id === saved.id || id === unrelated.id, pending: false, conflict: false }))
  calls.discover.mockImplementation(({ q, id }) => Promise.resolve(q
    ? { albums: [album, unrelated], tracks: [], release_card_aliases: { [saved.id]: album.id }, partial: false }
    : id === saved.id
      ? { albums: [saved], tracks: [{ ...tracks[0], id: '101', album: saved }], partial: false }
      : id === unrelated.id
        ? { albums: [unrelated], tracks: [], partial: false }
        : { albums: [album], tracks: [tracks[0]], partial: false }))
  const choices = await albumAudioCandidates(local, new Map(), false, new AbortController().signal)
  expect(choices.map(choice => choice.id)).toEqual(['101', tracks[0]!.id])
  expect(calls.saved.mock.calls.map(([id]) => id).sort()).toEqual([saved.id, album.id].sort())
  expect(savedEquivalentCandidate(choices)).toMatchObject({ state: 'prefer', candidate: { id: '101' } })
  expect(savedEquivalentCandidate(choices.filter(candidate => candidate.id !== '101'))).toEqual({ state: 'blocked', reason: 'SAVED_EQUIVALENT_TRACK_UNVERIFIED' })
  const different = { ...choices[1]!, id: 'ne-t-777', edition: { id: unrelated.id, title: album.title } }
  expect(savedEquivalentCandidate([...choices, different])).toEqual({ state: 'blocked', reason: 'SAVED_EQUIVALENT_AMBIGUOUS' })
  expect(savedEquivalentCandidate([different])).toEqual({ state: 'none' })
  calls.saved.mockRejectedValue(new Error('offline state unavailable'))
  const unchecked = await albumAudioCandidates(local, new Map(), false, new AbortController().signal)
  expect(savedEquivalentCandidate(unchecked)).toEqual({ state: 'blocked', reason: 'SAVED_EQUIVALENT_STATE_UNAVAILABLE' })
})

it('requires explicit selection and verifies the returned release before writing a draft binding', async () => {
  fixture()
  const signal = new AbortController().signal
  const candidates = await albumAudioCandidates(row(0), new Map(), false, signal)
  const [group] = albumReviewGroups(new Map([[0, { state: 'ambiguous', candidates }]]), ['ready'], draft)
  const edit = vi.fn().mockResolvedValue(true)
  const publish = (edition: string) => ({
    id: recordingId, title: tracks[0]!.title, duration_ms: tracks[0]!.duration_ms,
    metadata: { discovery_id: tracks[0]!.id, discovery_album_id: edition },
  })
  calls.publish.mockResolvedValueOnce(publish('mc-a-999')).mockResolvedValueOnce(publish(album.id))
  await expect(applyAudioAlbum(group!, edit, signal, vi.fn())).rejects.toThrow('Recording changed')
  expect(edit).not.toHaveBeenCalled()
  await applyAudioAlbum(group!, edit, signal, vi.fn())
  expect(calls.publish).toHaveBeenCalledWith(tracks[0]!.id, true)
  expect(edit).toHaveBeenCalledExactlyOnceWith({ kind: 'choose', index: 0, choice: {
    recording_id: recordingId, title: expect.stringContaining('Anathema Phase 1'),
  } })
})

it('does not group a track which could be linked to more than one recording within the same edition', async () => {
  fixture()
  const candidates = await albumAudioCandidates(row(0), new Map(), false, new AbortController().signal)
  expect(albumReviewGroups(new Map([[0, { state: 'ambiguous', candidates: [...candidates, { ...candidates[0]!, id: 'mc-t-251' }] }]]), ['ready'], draft)).toEqual([])
})

it('does not treat a URL embedded in local tags as an album lookup', async () => {
  const tagged = { ...row(0), tags: { ...row(0).tags!, album: 'https://example.invalid/file.mp3' } }
  expect(await albumAudioCandidates(tagged, new Map(), false, new AbortController().signal)).toEqual([])
  expect(calls.search).not.toHaveBeenCalled()
  expect(calls.discover).not.toHaveBeenCalled()
})

it('reads the next 12 tracks even when a first page of 24 is already usable', async () => {
  fixture()
  const pagedAlbum = { ...album, id: '100' }
  const pagedTracks = tracks.map((track, index) => ({ ...track, id: String(index + 101), album: pagedAlbum }))
  calls.discover.mockReset().mockImplementation(({ q, offset }) => Promise.resolve(q
    ? { albums: [pagedAlbum], partial: false, tracks: [] }
    : offset === 0
      ? { albums: [pagedAlbum], tracks: pagedTracks.slice(0, 24), partial: false, next_offset: 24 }
      : { albums: [], tracks: pagedTracks.slice(24), partial: false, next_offset: null }))
  const cache = new Map()
  const signal = new AbortController().signal
  const matches = await Promise.all(tracks.map((_, index) => albumAudioCandidates(row(index), cache, false, signal)))
  expect(matches.map(list => list[0]?.id)).toEqual(pagedTracks.map(track => track.id))
  expect(calls.discover.mock.calls.map(([request]) => request.offset)).toEqual([0, 0, 24])
})

it('falls back to regular search for soundtrack tags with different punctuation and credits', async () => {
  fixture()
  const release = { ...album, title: 'Example Game Original Soundtrack' }
  const track = { ...tracks[0]!, album: release, title: 'Opening Cue', artist: { name: 'Game Sound Team' } }
  calls.discover.mockReset().mockImplementation(({ q, id, scope }) => Promise.resolve(id
    ? { albums: [release], tracks: [track], partial: false }
    : { albums: q === 'Example Game' && !scope ? [release] : [], tracks: [], partial: false }))
  const local = { ...row(0), tags: { ...row(0).tags!, title: track.title, album: 'Example Game — OST',
    artists: [], album_artists: ['Game Sound Team'] } }
  const choices = await albumAudioCandidates(local, new Map(), false, new AbortController().signal)
  expect(choices.map(choice => choice.id)).toEqual([track.id])
  expect(calls.publish).not.toHaveBeenCalled()
  expect(await albumAudioCandidates({ ...local, tags: { ...local.tags, title: 'Opening Cue (Live)' } }, new Map(), false, new AbortController().signal)).toEqual([])
})

it('preserves usable results and flags an incomplete release without borrowing a different edition', async () => {
  fixture()
  const report = vi.fn()
  calls.discover.mockReset().mockImplementation(({ q, offset }) => Promise.resolve(q
    ? { albums: [album], partial: false }
    : offset === 0
      ? { albums: [album], tracks: [tracks[0]], partial: false, next_offset: 1 }
      : { albums: [{ ...album, id: 'mc-a-9000' }], tracks: [tracks[1]], partial: false }))
  const cache = new Map()
  const signal = new AbortController().signal
  expect((await albumAudioCandidates(row(0), cache, false, signal, report))[0]?.id).toBe(tracks[0]?.id)
  expect(await albumAudioCandidates(row(1), cache, false, signal, report)).toEqual([])
  expect(report).toHaveBeenCalledTimes(2)
})


it('checks the preferred source even when the initial title yields a five-track fallback', async () => {
  fixture()
  calls.plan.mockResolvedValue(['monochrome', 'netease'])
  const exact = { ...album, title: 'Persona 5 Royal: Original Soundtrack' }
  const fallback = { ...exact, id: 'ne-a-544', title: 'Persona 5 Royal: (Original Soundtrack)' }
  const local = tracks.slice(0, 30).map((_, i) => ({
    ...row(i), tags: { ...row(i).tags!, album: fallback.title },
  }))
  const exactTracks = tracks.slice(0, 30).map(track => ({ ...track, album: exact }))
  const fallbackTracks = exactTracks.slice(0, 5).map((track, i) => ({ ...track, album: fallback, id: `ne-t-${i + 1}` }))
  calls.discover.mockImplementation(({ q, id }) => Promise.resolve({
    albums: q === fallback.title ? [fallback] : q === 'Persona 5 Royal' ? [exact] : id === exact.id ? [exact] : [fallback],
    tracks: q ? [] : id === exact.id ? exactTracks : fallbackTracks, partial: false,
  }))
  const cache = new Map()
  const signal = new AbortController().signal
  const matches = await Promise.all(local.map(async (file, index) => [index, {
    state: 'ambiguous' as const, candidates: await albumAudioCandidates(file, cache, false, signal),
  }] as const))
  const groups = albumReviewGroups(new Map(matches), local.map(() => 'ready'), draft)
  expect(groups.map(item => [item.provider, item.rows.length])).toEqual([['monochrome', 30], ['netease', 5]])
  expect(calls.discover.mock.calls.filter(([request]) => request.q === 'Persona 5 Royal')).toHaveLength(1)
  expect(calls.publish).not.toHaveBeenCalled()
})

it('orders viable editions by metadata priority without changing any track bindings', async () => {
  fixture()
  calls.plan.mockResolvedValue(['monochrome', 'netease'])
  const fallback = { ...album, id: 'ne-a-544' }
  calls.discover.mockImplementation(({ q, id }) => Promise.resolve(q
    ? { albums: [fallback, album], partial: false }
    : { albums: [id === album.id ? album : fallback], partial: false,
        tracks: id === album.id ? [{ ...tracks[0]!, album }] : tracks.slice(0, 2).map((track, i) => ({ ...track, album: fallback, id: `ne-t-${i + 1}` })) }))
  const cache = new Map()
  const signal = new AbortController().signal
  const matches = await Promise.all([0, 1].map(async i => [i, {
    state: 'ambiguous' as const, candidates: await albumAudioCandidates(row(i), cache, false, signal),
  }] as const))
  expect(albumReviewGroups(new Map(matches), ['ready', 'ready'], draft).map(group => [group.provider, group.rows.length]))
    .toEqual([['monochrome', 1], ['netease', 2]])
})
