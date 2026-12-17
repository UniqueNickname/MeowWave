import type { Ref } from 'vue'
import type { useDownloadInventory } from '../../../features/manage-downloads'
import type { Messages } from '../../../shared/i18n'
import { ref } from 'vue'
import { removeDownload } from '../../../shared/platform'

export function usePlayerDownloadRemoval(
  inventory: ReturnType<typeof useDownloadInventory>,
  busy: Ref<boolean>,
  current: () => boolean,
  complete: (title: string) => void,
  failed: (key: keyof Messages) => void,
) {
  const removing = ref(false)
  const removalTarget = ref<{ id: string; title: string }>()

  function requestRemove(recording: { id: string; title: string }) {
    if (busy.value || inventory.downloading.value || removing.value) return
    removalTarget.value = recording
  }

  async function confirmRemove() {
    const target = removalTarget.value
    if (!target || removing.value) return
    removing.value = true
    try {
      await removeDownload(target.id)
      if (current()) {
        inventory.removed(target.id)
        removalTarget.value = undefined
        complete(target.title)
      }
    } catch (reason) {
      if (current()) {
        const key = reason === 'DOWNLOAD_IN_USE' ? 'downloadInUse'
          : reason === 'DOWNLOAD_DELETE_PROTECTED' ? 'downloadDeleteProtected'
            : reason === 'DOWNLOAD_BUSY' ? 'downloadBusy' : 'downloadRemoveFailed'
        failed(key)
        void inventory.refresh()
      }
    } finally {
      if (current()) removing.value = false
    }
  }

  return { removing, removalTarget, requestRemove, confirmRemove }
}
