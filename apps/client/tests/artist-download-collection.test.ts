import type { CatalogEntry, DiscoveryResult, DownloadItem } from '../src/shared/platform'
import { expect, it } from 'vitest'
import { artistDownloadRows } from '../src/pages/workspace/model/useArtistDownloadCollection'

it('includes verified local files through exact person and recording links, not names', () => {
  const local: Extract<CatalogEntry, { kind: 'recording' }> = {
    kind: 'recording', recording: { id: 'known', title: 'Catalog title', duration_ms: 180000, artists: [], version_kind: 'original' },
  }
  const artist = { id: 'mc-b-9', name: 'Same name', artwork: null }
  const discovery: DiscoveryResult = {
    artists: [artist], albums: [], next_offset: null, partial: false,
    canonical_artists: { 'mc-b-9': 'person', 'ne-b-8': 'person' },
    tracks: [{ id: 'mc-t-7', title: 'track', artist, album: null, duration_ms: 180000, explicit: false }],
  }
  const file = (id: string, patch: Partial<DownloadItem> = {}): DownloadItem => ({
    recording_id: id, title: id, artist: 'Same name', size_bytes: 100, duration_ms: 180000, ...patch,
  })
  const result = artistDownloadRows({ kind: 'artist', id: 'person', title: 'Same name' }, discovery, [local], [
    file('unknown'),
    file('namesake', { discovery_artist_id: 'mc-b-29' }),
    file('known', { saved_at: 10 }),
    file('another', { discovery_artist_id: 'ne-b-8', saved_at: 30 }),
    file('matched-track', { discovery_track_id: 'mc-t-7', saved_at: 20 }),
    file('matched-track', { discovery_track_id: 'mc-t-7', saved_at: 20 }),
  ])
  expect(result.map(row => row.item.recording_id)).toEqual(['another', 'matched-track', 'known'])
  expect(result[2]?.entry.recording.title).toBe('Catalog title')
  expect(artistDownloadRows({ kind: 'recent' }, discovery, [local], [file('known')])).toEqual([])
})

it('resolves artwork only through exact album ids and verified release-card aliases', () => {
  const artist = { id: 'artist', name: 'Artist', artwork: null }
  const album = { id: 'mc-a-1', title: 'Same title', artist, artwork: 'https://cover.example/right.webp' }
  const namesake = { ...album, id: 'mc-a-2', artwork: 'https://cover.example/wrong.webp' }
  const discovery: DiscoveryResult = {
    artists: [artist], albums: [album, namesake], tracks: [], next_offset: null, partial: false,
    release_card_aliases: { 'dz-a-3': album.id },
  }
  const file = (id: string, albumId?: string): DownloadItem => ({
    recording_id: id, title: id, artist: 'Artist', album: album.title, size_bytes: 100, duration_ms: 180000,
    discovery_artist_id: artist.id, discovery_album_id: albumId,
  })
  const rows = artistDownloadRows({ kind: 'artist', id: artist.id, title: artist.name }, discovery, [], [
    file('exact', album.id), file('merged', 'dz-a-3'), file('different', namesake.id), file('name-only'),
  ])
  const artwork = Object.fromEntries(rows.map(row => [row.item.recording_id, row.albumArtwork.url]))
  expect(artwork).toEqual({ exact: album.artwork, merged: album.artwork, different: namesake.artwork, 'name-only': undefined })
})

it('keeps a verified local release id even if neither provider nor online discography has artwork', () => {
  const recording: Extract<CatalogEntry, { kind: 'recording' }> = {
    kind: 'recording', recording: {
      id: 'track', title: 'Track', artists: [], version_kind: 'original',
      metadata: { revision: 1, status: 'catalog', release_id: 'release' },
    },
  }
  const rows = artistDownloadRows({ kind: 'artist', id: 'artist', title: 'Artist' }, undefined, [recording], [
    { recording_id: 'track', title: 'Track', size_bytes: 10, duration_ms: 1 },
  ], [{ kind: 'release', release: { id: 'release', title: 'Release', artists: [] } }])
  expect(rows[0]?.albumArtwork).toEqual({ releaseId: 'release', url: undefined })
})
