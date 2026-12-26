import type { Ref } from 'vue'
import type { useDownloadInventory } from '../../../features/manage-downloads'
import type { Messages } from '../../../shared/i18n'
import { ref } from 'vue'
import { removeDownload, upgradeDownload } from '../../../shared/platform'
import { isStorageDownloadWaiting } from '../../../shared/platform/downloads'

export function usePlayerDownloadRemoval(
  inventory: ReturnType<typeof useDownloadInventory>,
  busy: Ref<boolean>,
  current: () => boolean,
  complete: (title: string) => void,
  upgraded: (title: string) => void,
  failed: (key: keyof Messages) => void,
) {
  const removing = ref(false)
  const removalTarget = ref<{ id: string; title: string }>()

  function requestRemove(recording: { id: string; title: string }) {
    if (removing.value) return
    removalTarget.value = recording
  }

  async function confirmRemove() {
    const target = removalTarget.value
    if (!target || removing.value) return
    if (busy.value || inventory.transferBusy.value) {
      failed('downloadManageBusy')
      return
    }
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

  async function confirmUpgrade() {
    const target = removalTarget.value
    if (!target || removing.value) return
    if (busy.value || inventory.transferBusy.value) {
      failed('downloadManageBusy')
      return
    }
    removalTarget.value = undefined
    removing.value = true
    inventory.manualId.value = target.id
    try {
      await upgradeDownload(target.id)
      if (current()) {
        await inventory.complete(target.id)
        upgraded(target.title)
      }
    } catch (reason) {
      if (current() && !isStorageDownloadWaiting(reason)) {
        const error = reason instanceof Error ? reason.message : reason
        failed(error === 'DOWNLOAD_NO_BETTER_QUALITY' ? 'downloadNoBetterQuality'
          : error === 'DOWNLOAD_QUALITY_UNKNOWN' ? 'downloadQualityUnknown'
            : error === 'DOWNLOAD_STORAGE_PENDING' ? 'downloadStoragePending'
              : error === 'MONOCHROME_AUTH_REQUIRED' ? 'monochromeAuthenticationRequired'
                : error === 'EXTERNAL_PROVIDER_AUTHENTICATION_REQUIRED' ? 'musicProviderAuthenticationRequired'
                  : error === 'DOWNLOAD_CANCELED' ? 'downloadCanceled'
                    : error === 'DOWNLOAD_BUSY' ? 'downloadBusy' : 'downloadUpgradeFailed')
        void inventory.refresh()
      }
    } finally {
      if (current()) {
        if (inventory.manualId.value === target.id) inventory.manualId.value = undefined
        removing.value = false
        void inventory.refreshJobs()
      }
    }
  }

  return { removing, removalTarget, requestRemove, confirmRemove, confirmUpgrade }
}
