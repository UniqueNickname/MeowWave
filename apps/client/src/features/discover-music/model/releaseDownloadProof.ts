import type { PlaybackTrack } from '../../../entities/playback-queue'
import type { CatalogTrack, DiscoveryResult, DiscoveryTrack, DownloadItem } from '../../../shared/platform'
import { findDiscoveryDownload } from './discoveryDownloadRows'

export function directReleaseDownload(
  releaseId: string | undefined, track: DiscoveryTrack, items: DownloadItem[] | undefined,
  recordingId: string | undefined, localTracks: CatalogTrack[],
) {
  // Existing generic catalog matching must not classify a distinctly placed
  // peer album file as the current row. A verified scope is needed below.
  const direct = releaseId ? items?.filter(item => !item.discovery_album_id
    || item.discovery_album_id === releaseId) : items
  return findDiscoveryDownload(track, direct, recordingId, localTracks)
}

/** Only a fresh server proof for this exact open release may link a peer file. */
export function releasePeerDownload(
  releaseId: string | undefined,
  result: DiscoveryResult,
  track: DiscoveryTrack,
  items: DownloadItem[] | undefined,
): DownloadItem | undefined {
  const proof = result.verified_release_recording_pairs
  if (!releaseId || proof?.release_id !== releaseId || track.album?.id !== releaseId
    || !proof.peer_release_id || result.partial || result.next_offset !== null) return undefined
  const peer = proof.pairs[track.id]
  if (!peer || Object.values(proof.pairs).filter(id => id === peer).length !== 1) return undefined
  // Require exact peer album placement and track identity on the managed row.
  const matches = items?.filter(item => item.discovery_album_id === proof.peer_release_id
    && item.discovery_track_id === peer) ?? []
  return matches.length === 1 ? matches[0] : undefined
}

/** Use the actual managed recording ID, retaining the file's original ownership. */
export function releasePlayback(track: DiscoveryTrack, item?: DownloadItem, artwork?: string): PlaybackTrack {
  if (!item) return { kind: 'discovery', track, artwork }
  return {
    kind: 'catalog',
    localOnly: true,
    recording: {
      id: item.recording_id, title: item.title, artists: [], duration_ms: item.duration_ms,
      version_kind: 'unknown',
      metadata: {
        revision: 0, status: 'provider', artist_label: item.artist ?? undefined,
        album_title: item.album ?? undefined, discovery_id: item.discovery_track_id ?? undefined,
        discovery_album_id: item.discovery_album_id ?? undefined,
      },
    },
  }
}
