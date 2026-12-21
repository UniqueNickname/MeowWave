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
