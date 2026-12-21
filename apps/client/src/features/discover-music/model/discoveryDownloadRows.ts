import type { CatalogTrack, DiscoveryTrack, DownloadItem } from '../../../shared/platform'
import { matchesLocalRecording } from './recordingIdentity'

export function findDiscoveryDownload(
  track: DiscoveryTrack,
  items: DownloadItem[] | undefined,
  recordingId: string | undefined,
  localTracks: CatalogTrack[],
) {
  return items?.find(item => item.discovery_track_id === track.id || item.identity_keys?.includes(`discovery:${track.id}`)
    || (recordingId !== undefined && item.recording_id === recordingId)
    || localTracks.some(local => local.id === item.recording_id && matchesLocalRecording(track, local)))
}

export function discoveryDownloadState(item: DownloadItem | undefined, pending: boolean | undefined, busy: boolean) {
  return {
    downloaded: Boolean(item),
    audio: item?.file_details?.audio,
    pending,
    disabled: Boolean(item) && busy,
  }
}
