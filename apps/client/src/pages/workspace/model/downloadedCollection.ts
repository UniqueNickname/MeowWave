import type { CatalogEntry, DownloadItem } from '../../../shared/platform'
import { downloadDiscoveryId, downloadedAlbum } from '../../../entities/playback-queue'

type TrackEntry = Extract<CatalogEntry, { kind: 'recording' }>

export interface DownloadedCollectionRow {
  item: DownloadItem
  entry: TrackEntry
  albumArtwork: { releaseId?: string; url?: string }
}

/** Profile-local inventory evidence, without inventing catalog IDs from names. */
export function downloadedTrackEntry(item: DownloadItem): TrackEntry {
  const album = downloadedAlbum(item)
  return {
    kind: 'recording',
    recording: {
      id: item.recording_id, title: item.title, artists: [], duration_ms: item.duration_ms, version_kind: 'unknown',
      metadata: {
        revision: 0, status: 'provider', artist_label: item.artist ?? undefined, album_title: item.album ?? undefined,
        discovery_album_id: item.discovery_album_id ?? undefined, discovery_id: downloadDiscoveryId(item),
        discovery_artist_id: item.discovery_artist_id ?? undefined,
        ...(album?.kind === 'release' ? { release_id: album.id } : {}),
      },
    },
  }
}

export function downloadedCollectionRows(files: readonly DownloadItem[]): DownloadedCollectionRow[] {
  const seen = new Set<string>()
  return [...files].sort((a, b) => (b.saved_at ?? 0) - (a.saved_at ?? 0) || a.recording_id.localeCompare(b.recording_id))
    .flatMap((item) => {
      if (seen.has(item.recording_id)) return []
      seen.add(item.recording_id)
      const entry = downloadedTrackEntry(item)
      const albumArtwork = {
        releaseId: entry.recording.metadata?.release_id,
        url: item.artwork_key?.startsWith('https://') ? item.artwork_key : undefined,
      }
      return [{ item, entry, albumArtwork }]
    })
}
