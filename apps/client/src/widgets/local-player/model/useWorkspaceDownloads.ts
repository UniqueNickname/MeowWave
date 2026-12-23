import type { useDownloadInventory } from '../../../features/manage-downloads'
import type { Messages } from '../../../shared/i18n'
import type { CatalogTrack } from '../../../shared/platform'
import type { PlaybackController } from './usePlaybackController'
import { computed, onScopeDispose, watch } from 'vue'
import { useAlbumDownloadQueue } from '../../../features/discover-music'
import { usePlayerDownloadRemoval } from './usePlayerDownloadRemoval'

interface Options {
  failed: (key: keyof Messages) => void
  removed: (title: string) => void
  completed: (title: string) => void
  upgraded: (title: string) => void
}

/** Download jobs and registry have their own lifecycle; playback consumes the inventory. */
export function useWorkspaceDownloads(
  inventory: ReturnType<typeof useDownloadInventory>,
  controller: PlaybackController,
  options: Options,
) {
  const { snapshot, currentRecording, actions, busy } = controller
  const { downloadedIds, downloadItems, queuedDownloads, manualId, pendingIds, downloading } = inventory
  const albumDownloads = useAlbumDownloadQueue()
  watch(() => albumDownloads?.activeCatalogId.value, id => { manualId.value = id }, { flush: 'sync' })
  const queuedCurrent = computed(() => currentRecording.value && albumDownloads?.pending({ kind: 'catalog', track: currentRecording.value })
    || actions.entry.value?.kind === 'discovery' && albumDownloads?.pending({ kind: 'discovery', track: actions.entry.value.track }))
  let disposed = false
  onScopeDispose(() => { disposed = true })
  const { removing, removalTarget, requestRemove, confirmRemove, confirmUpgrade } = usePlayerDownloadRemoval(
    inventory, busy, () => !disposed, options.removed, options.upgraded, options.failed,
  )
  async function playerDownload() {
    const title = snapshot.value?.title
    if (!title) return
    const target = actions.removal(title)
    if (actions.downloaded.value && target) {
      requestRemove({ id: target.recording_id, title: target.title })
      return
    }
    if (currentRecording.value) {
      downloadRecording(currentRecording.value)
      return
    }
    const entry = actions.entry.value
    if (entry?.kind === 'discovery') {
      albumDownloads?.enqueueTrack({ kind: 'discovery', track: entry.track })
      return
    }
    try {
      await actions.submit('download')
    } catch {
      options.failed('discoveryNoAudio')
    }
  }

  function downloadRecording(recording: CatalogTrack) {
    if (downloadedIds.value.has(recording.id)) {
      requestRemove(recording)
      return
    }
    if (pendingIds.value.has(recording.id)) return
    albumDownloads?.enqueueTrack({ kind: 'catalog', track: recording })
  }

  function completeDownload(recording: CatalogTrack, manual: boolean) {
    if (disposed) return
    const publication = inventory.complete(recording.id)
    if (manual) options.completed(recording.title)
    return publication
  }

  return {
    downloadedIds, downloadItems, queuedDownloads, pendingIds, downloading,
    removing, removalTarget, requestRemove, confirmRemove, confirmUpgrade, playerDownload, downloadRecording, completeDownload, queuedCurrent,
  }
}

export type WorkspaceDownloads = ReturnType<typeof useWorkspaceDownloads>
