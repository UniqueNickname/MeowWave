import type { DownloadItem } from '../src/shared/platform'
import { describe, expect, it } from 'vitest'
import { localCollectionDownloads } from '../src/pages/workspace/model/localCollectionDownloads'

const base: DownloadItem = {
  recording_id: 'local-recording', title: 'Saved song', size_bytes: 4096,
  duration_ms: 180000, artist: 'Band', album: 'Album',
  discovery_album_id: '456', discovery_artist_id: '123',
}

describe('local collection downloads', () => {
  it('uses exact local IDs even when the file has no discovery track ID', () => {
    const rows = localCollectionDownloads({ kind: 'discovery', scope: 'release', id: '456', title: 'Album' }, [
      base, { ...base, recording_id: 'unrelated', discovery_album_id: '789' },
      { ...base, recording_id: 'name-only', discovery_album_id: null },
    ])
    expect(rows.map(row => row.recording.id)).toEqual(['local-recording'])
    expect(rows[0]?.recording.title).toBe('Saved song')
  })

  it('uses the exact canonical release association or saved membership', () => {
    const saved = { ...base, discovery_album_id: null, artwork_key: 'canonical-album' }
    expect(localCollectionDownloads({ kind: 'discovery', scope: 'release', id: '456', title: 'Album', catalogId: 'canonical-album' }, [saved])).toHaveLength(1)
    expect(localCollectionDownloads({ kind: 'release', id: 'canonical-album', title: 'Album' }, [saved])).toHaveLength(1)
    expect(localCollectionDownloads({ kind: 'discovery', scope: 'release', id: '456', title: 'Album' }, [saved], [['catalog:local-recording']])).toHaveLength(1)
  })

  it('does not match artists by name and deduplicates local recordings', () => {
    expect(localCollectionDownloads({ kind: 'discovery', scope: 'artist', id: '123', title: 'Band' }, [
      base, base, { ...base, recording_id: 'wrong', discovery_artist_id: '999' },
    ]).map(row => row.recording.id)).toEqual(['local-recording'])
  })
})
