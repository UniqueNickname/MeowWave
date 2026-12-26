import type { DiscoveryResult, DiscoveryTrack, DownloadItem } from '../src/shared/platform'
import { expect, it } from 'vitest'
import { directReleaseDownload, releasePeerDownload, releasePlayback } from '../src/features/discover-music/model/releaseDownloadProof'
import { withoutReleaseRecordingProof } from '../src/features/discover-music/model/useCatalogDiscovery'

const artist = { id: '1', name: 'Synthetic artist', artwork: null }
const album = { id: '20', title: 'Synthetic album', artist, artwork: null }
const track: DiscoveryTrack = { id: '100', title: 'Movement', artist, album, duration_ms: 100_000, explicit: false }
const result: DiscoveryResult = {
  artists: [artist], albums: [album], tracks: [track], partial: false, next_offset: null,
  verified_release_recording_pairs: { release_id: album.id, peer_release_id: 'mc-a-20', pairs: { '100': 'mc-t-100' } },
}
const peer: DownloadItem = {
  recording_id: 'peer-recording', title: track.title, artist: artist.name,
  album: album.title, discovery_album_id: 'mc-a-20', discovery_track_id: 'mc-t-100',
  duration_ms: 100_000, size_bytes: 4096,
}
const direct: DownloadItem = { ...peer, recording_id: 'current-recording', discovery_album_id: album.id, discovery_track_id: track.id }

it('counts and plays the exact existing peer file without changing its recording ID', () => {
  const item = releasePeerDownload(album.id, result, track, [peer])
  expect(item).toBe(peer)
  expect(releasePlayback(track, item)).toMatchObject({ kind: 'catalog', localOnly: true, recording: { id: peer.recording_id } })
  expect(directReleaseDownload(album.id, track, [peer], undefined, [])).toBeUndefined()
})

it('does not replace the exact local file when both edition files are present', () => {
  const current = directReleaseDownload(album.id, track, [peer, direct], undefined, [])
  expect(current).toBe(direct)
  expect(releasePeerDownload(album.id, result, track, [peer, direct])).toBe(peer)
  expect(releasePlayback(track, current ? undefined : peer)).toMatchObject({ kind: 'discovery', track: { id: track.id } })
})

it('does not reuse aliases from revocation, offline, another release, partial results or ambiguity', () => {
  expect(releasePeerDownload(album.id, withoutReleaseRecordingProof(result), track, [peer])).toBeUndefined()
  expect(withoutReleaseRecordingProof(result).tracks).toEqual(result.tracks)
  expect(result.verified_release_recording_pairs).toBeDefined()
  expect(releasePeerDownload(album.id, { ...result, partial: true }, track, [peer])).toBeUndefined()
  expect(releasePeerDownload('21', result, track, [peer])).toBeUndefined()
  expect(releasePeerDownload(album.id, result, track, [{ ...peer, discovery_album_id: 'mc-a-21' }])).toBeUndefined()
  expect(releasePeerDownload(album.id, result, track, [peer, { ...peer, recording_id: 'second-peer' }])).toBeUndefined()
  expect(releasePeerDownload(album.id, { ...result, verified_release_recording_pairs: {
    release_id: album.id, peer_release_id: 'mc-a-20', pairs: { '100': 'mc-t-100', '101': 'mc-t-100' },
  } }, track, [peer])).toBeUndefined()
})
