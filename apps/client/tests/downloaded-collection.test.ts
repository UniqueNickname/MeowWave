import type { DownloadItem } from '../src/shared/platform'
import { expect, it } from 'vitest'
import { catalogPlaybackTracks } from '../src/entities/playback-queue'
import { downloadedCollectionRows } from '../src/pages/workspace/model/downloadedCollection'

it('orders the full verified collection by save date and preserves exact local identity', () => {
  const file = (recording_id: string, saved_at: number, details?: Partial<DownloadItem>): DownloadItem => ({
    recording_id, saved_at, title: recording_id, size_bytes: 100, duration_ms: 180000, artist: 'Artist', album: 'Album',
    ...details,
  })
  const files = Array.from({ length: 45 }, (_, position) => file(`track-${position}`, position))
  files.push(file('track-44', 44), file('first', 50, {
    discovery_track_id: '1234', discovery_artist_id: '5678', discovery_album_id: '9012',
    artwork_key: 'https://example.test/cover.webp',
  }))
  const rows = downloadedCollectionRows(files)
  expect(rows).toHaveLength(46)
  expect(rows.map(row => row.item.recording_id).slice(0, 3)).toEqual(['first', 'track-44', 'track-43'])
  expect(rows[0]?.entry.recording.metadata).toMatchObject({
    discovery_id: '1234', discovery_artist_id: '5678', discovery_album_id: '9012', album_title: 'Album',
  })
  expect(rows[0]?.entry.recording.artists).toEqual([])
  expect(rows[0]?.albumArtwork.url).toBe('https://example.test/cover.webp')
  const all = catalogPlaybackTracks(rows.map(row => row.entry.recording), { localOnly: true })
  expect(all).toHaveLength(46)
  expect(all.every(track => track.localOnly)).toBe(true)
  expect(all.at(-1)?.recording.id).toBe('track-0')
  expect(downloadedCollectionRows([])).toEqual([])
})
