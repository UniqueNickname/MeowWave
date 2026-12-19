import type { Ref } from 'vue'
import type { PlaybackController } from './usePlaybackController'
import type { WorkspaceDownloads } from './useWorkspaceDownloads'
import { proxyRefs } from 'vue'

/** Shallow unwrapping matches workspace templates without unwrapping nested lyrics refs. */
export function createPlaybackSessionView(controller: PlaybackController, downloads: WorkspaceDownloads, expanded: Ref<boolean>) {
  const {
    recentTracks, lyricsWorkspace, seekLyrics, enqueueTrack, openRecording, openManagedTrack, playContext,
    playContextItem, playQueueItem, startRadio, startWave, startPreparedRadio, radioView, radioCanNext, retryRadio, replayRadio, nextTrack, busy, phase,
    activeRecordingId, activeQueueId, activeTrackKey, playing, toggleContextItem, contextItems, displayedContext, displayedManual, moveShuffledManual,
  } = controller
  const { requestRemove, downloadRecording, completeDownload, downloading, downloadedIds, downloadItems, queuedDownloads, pendingIds } = downloads
  return proxyRefs({
    presentation: { controller, downloads },
    expanded, recentTracks, lyricsWorkspace, seekLyrics, enqueueTrack, openRecording, openManagedTrack, requestRemove,
    playContext, playContextItem, playQueueItem, downloadRecording, completeDownload, startRadio, startWave, startPreparedRadio, radioView, radioCanNext,
    retryRadio, replayRadio, nextTrack, busy, phase, downloading, downloadedIds, downloadItems, queuedDownloads, pendingIds,
    activeRecordingId, activeQueueId, activeTrackKey, playing, toggleContextItem, contextItems, displayedContext, displayedManual, moveShuffledManual,
  })
}

export type PlaybackSessionView = ReturnType<typeof createPlaybackSessionView>
