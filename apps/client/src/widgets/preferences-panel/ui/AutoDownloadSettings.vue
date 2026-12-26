<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { AutoDownloadPolicy, AutoDownloadSettings, DirectoryProgress } from '../../../shared/platform/downloads'
import { Download, FolderOpen } from '@lucide/vue'
import { computed, onMounted, onUnmounted, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { useRouter } from 'vue-router'
import { beginProfileMove, cancelDirectoryMigration, endProfileMove, readAutoDownloadPolicy, restartForDirectoryMigration, setAutoDownloadPolicy, setDownloadDirectory } from '../../../shared/platform/downloads'
import { UiButton, UiPanel, UiSwitch } from '../../../shared/ui'
import ProfileDirectoryMoveDialog from './ProfileDirectoryMoveDialog.vue'

const { t, locale } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const original = ref<AutoDownloadPolicy>()
const enabled = ref(false)
const autoCleanupEnabled = ref(true)
const budget = ref<number | string>(0)
const reserve = ref<number | string>(0)
const directorySettings = ref<AutoDownloadSettings>()
const rootDraft = ref('')
const changingDirectory = ref(false)
const directoryError = ref('')
const restarting = ref(false)
const moveDialog = ref(false)
const moveProgress = ref<DirectoryProgress>({ phase: 'preparing', files_done: 0, files_total: 0, bytes_done: 0, bytes_total: 0 })
let moveSuspended = false
const busy = ref(false)
const saveFailed = ref(false)
const gb = 1000000000
const mb = 1000000
const maxBytes = 1099511627776
let disposed = false
let timer: ReturnType<typeof setInterval> | undefined
let debounce: ReturnType<typeof setTimeout> | undefined
let refreshing = false
let saving: Promise<boolean> | undefined
let directoryRevision = 0
let profileRevision = 0
const router = useRouter()

function rounded(bytes: number, unit: number) {
  return Math.round(bytes / unit * 100) / 100
}

function bytes(value: number | string, unit: number, saved: number) {
  if (typeof value !== 'number' || !Number.isFinite(value)) return -1
  return value === rounded(saved, unit) ? saved : Math.round(value * unit)
}

const draft = computed<AutoDownloadPolicy | undefined>(() => {
  if (!original.value) return undefined
  return {
    enabled: enabled.value,
    auto_cleanup_enabled: autoCleanupEnabled.value,
    max_managed_bytes: bytes(budget.value, gb, original.value.max_managed_bytes),
    reserve_free_bytes: bytes(reserve.value, mb, original.value.reserve_free_bytes),
  }
})
const valid = computed(() => Boolean(draft.value && [draft.value.max_managed_bytes, draft.value.reserve_free_bytes].every(value => value >= 0 && value <= maxBytes)))
function samePolicy(left: AutoDownloadPolicy, right: AutoDownloadPolicy) {
  return left.enabled === right.enabled && left.auto_cleanup_enabled === right.auto_cleanup_enabled && left.max_managed_bytes === right.max_managed_bytes && left.reserve_free_bytes === right.reserve_free_bytes
}
const dirty = computed(() => Boolean(draft.value && original.value && !samePolicy(draft.value, original.value)))
const directoryDirty = computed(() => rootDraft.value.trim() !== (directorySettings.value?.storage_root ?? '') || Boolean(directorySettings.value?.legacy_audio_only))
const pending = computed(() => Boolean(directorySettings.value?.directory_migration_pending))
const used = computed(() => directorySettings.value?.used_bytes)
const usage = computed(() => {
  const max = original.value?.max_managed_bytes ?? 0
  return max > 0 ? Math.min(100, (used.value ?? 0) / max * 100) : (used.value ? 100 : 0)
})
function formatGb(value: number) {
  return new Intl.NumberFormat(locale.value, { maximumFractionDigits: 2 }).format(value / gb)
}
function initialize(policy: AutoDownloadPolicy) {
  original.value = policy
  enabled.value = policy.enabled
  autoCleanupEnabled.value = policy.auto_cleanup_enabled
  budget.value = rounded(policy.max_managed_bytes, gb)
  reserve.value = rounded(policy.reserve_free_bytes, mb)
}
function updateDirectory(policy: AutoDownloadSettings, resetDraft = false) {
  // Refreshes must not discard a folder that the user has typed but not applied.
  const clean = rootDraft.value.trim() === (directorySettings.value?.storage_root ?? '')
  directorySettings.value = { ...policy }
  if (resetDraft || clean) rootDraft.value = policy.storage_root ?? ''
}
async function refresh() {
  if (refreshing || moveDialog.value || changingDirectory.value || restarting.value) return
  refreshing = true
  const revision = directoryRevision
  try {
    const policy = await readAutoDownloadPolicy()
    if (!policy || disposed || revision !== directoryRevision) return
    const scopeChanged = directorySettings.value?.profile_directory !== policy.profile_directory
      || directorySettings.value?.device_id !== policy.device_id
    if (!original.value || scopeChanged) {
      profileRevision++
      clearDebounce()
      saveFailed.value = false
      initialize(policy)
    }
    updateDirectory(policy, scopeChanged)
  } catch {
    // No native download runtime or active local profile.
  } finally {
    refreshing = false
  }
}

function clearDebounce() {
  clearTimeout(debounce)
  debounce = undefined
}
function scheduleSave() {
  clearDebounce()
  if (disposed || moveDialog.value || changingDirectory.value || restarting.value || saving || !dirty.value || !valid.value || saveFailed.value) return
  debounce = setTimeout(() => { void savePolicy() }, 300)
}
watch([enabled, autoCleanupEnabled, budget, reserve], () => {
  saveFailed.value = false
  scheduleSave()
})
function savePolicy(): Promise<boolean> {
  clearDebounce()
  if (saving) return saving
  if (disposed || !dirty.value || !valid.value || !draft.value) return Promise.resolve(!dirty.value)
  const snapshot = { ...draft.value }
  const scope = directorySettings.value?.profile_directory
  const device = directorySettings.value?.device_id
  const revision = profileRevision
  busy.value = true
  saveFailed.value = false
  saving = (async () => {
    try {
      const policy = await setAutoDownloadPolicy(snapshot, scope, device)
      if (disposed || revision !== profileRevision) return false
      // A newer edit is already in the refs: acknowledge only the saved baseline.
      const unchanged = draft.value && samePolicy(draft.value, snapshot)
      if (unchanged) initialize(policy)
      else original.value = policy
      return true
    } catch {
      if (!disposed && revision === profileRevision) saveFailed.value = true
      return false
    } finally {
      busy.value = false
      saving = undefined
      scheduleSave()
    }
  })()
  return saving
}
async function flushPolicy() {
  clearDebounce()
  if (saving && !await saving) return false
  while (dirty.value && valid.value && !saveFailed.value) {
    if (disposed || !await savePolicy()) return false
  }
  return !dirty.value
}
const removeNavigationGuard = router.beforeEach(async () => {
  if (moveDialog.value || changingDirectory.value || restarting.value) return false
  // Ordinary navigation flushes pending valid changes. Invalid input is not persisted.
  if (dirty.value && valid.value) return flushPolicy()
  return true
})
onMounted(() => {
  void refresh()
  timer = setInterval(refresh, 5000)
})
onUnmounted(() => {
  disposed = true
  clearDebounce()
  clearInterval(timer)
  removeNavigationGuard()
  if (moveSuspended) endProfileMove()
})

function migrationError(code: string) {
  return t(code === 'DOWNLOAD_DIRECTORY_NOT_EMPTY' ? 'autoDownloadDirectoryNotEmpty'
    : code === 'DOWNLOAD_BUSY' ? 'autoDownloadDirectoryBusy'
      : code === 'DOWNLOAD_DIRECTORY_INVALID' ? 'autoDownloadDirectoryInvalid'
        : code === 'AUDIO_LINK_STORAGE_UNAVAILABLE' ? 'audioLinkStorageUnavailable'
          : 'autoDownloadMigrationFailed')
}
async function directoryAction(action: () => Promise<AutoDownloadSettings>, flush = true) {
  if (changingDirectory.value || restarting.value) return
  changingDirectory.value = true
  directoryRevision++
  directoryError.value = ''
  try {
    // Never race a pending policy DB write against an explicit migration request.
    if (flush && !await flushPolicy()) return
    const result = await action()
    if (!disposed) updateDirectory(result, !result.directory_migration_pending)
  } catch (reason) {
    if (!disposed) directoryError.value = migrationError(reason instanceof Error ? reason.message : String(reason))
  } finally {
    changingDirectory.value = false
    scheduleSave()
  }
}
async function saveDirectory() {
  if (!directoryDirty.value || pending.value || changingDirectory.value) return
  const root = rootDraft.value.trim() || null
  changingDirectory.value = true
  directoryRevision++
  directoryError.value = ''
  moveProgress.value = { phase: 'preparing', files_done: 0, files_total: 0, bytes_done: 0, bytes_total: 0 }
  moveDialog.value = true
  try {
    if (!await flushPolicy()) {
      moveDialog.value = false
      return
    }
    await beginProfileMove()
    moveSuspended = true
    const result = await setDownloadDirectory(root, (progress) => {
      moveProgress.value = progress.phase === 'copying'
        ? progress
        : { ...moveProgress.value, phase: progress.phase }
    })
    if (!disposed) updateDirectory(result, !result.directory_migration_pending)
    if (!result.directory_migration_pending) closeMove()
  } catch (reason) {
    directoryError.value = migrationError(reason instanceof Error ? reason.message : String(reason))
    releaseMove()
  } finally {
    changingDirectory.value = false
    scheduleSave()
  }
}
function releaseMove() {
  if (moveSuspended) {
    endProfileMove()
    moveSuspended = false
  }
}
function closeMove() {
  releaseMove()
  moveDialog.value = false
  void refresh()
}
async function cancelMove() {
  if (!moveDialog.value) {
    await directoryAction(cancelDirectoryMigration, false)
    return
  }
  if (changingDirectory.value || restarting.value) return
  changingDirectory.value = true
  moveProgress.value = { ...moveProgress.value, phase: 'finishing' }
  directoryError.value = ''
  try {
    const result = await cancelDirectoryMigration()
    if (!disposed) updateDirectory(result, true)
    closeMove()
  } catch (reason) {
    directoryError.value = migrationError(reason instanceof Error ? reason.message : String(reason))
  } finally {
    changingDirectory.value = false
    scheduleSave()
  }
}
async function restart() {
  if (!pending.value || changingDirectory.value || restarting.value) return
  restarting.value = true
  directoryError.value = ''
  try {
    // All policy writes were flushed before staging; no database read or
    // write is permitted between the verified copy and cutover.
    await restartForDirectoryMigration()
    // Keep the modal and IPC suspension until the process actually exits.
  } catch {
    directoryError.value = t('autoDownloadRestartFailed')
    restarting.value = false
    releaseMove()
    directorySettings.value = directorySettings.value ? { ...directorySettings.value, directory_migration_pending: false } : undefined
  }
}

</script>

<template>
  <UiPanel v-if="original" aria-labelledby="auto-download-heading">
    <h2 id="auto-download-heading">
      <Download :size="20" aria-hidden="true" /><span>{{ t('autoDownloadTitle') }}</span>
    </h2>
    <p :class="$style.hint">
      {{ t('autoDownloadDescription') }}
    </p>
    <form :class="$style.form" @submit.prevent>
      <div :class="$style.row">
        <div :class="$style.copy">
          <label for="auto-download-enabled">{{ t('autoDownloadEnabled') }}</label>
          <span :class="$style.hint">{{ t('autoDownloadEnabledHint') }}</span>
        </div>
        <UiSwitch id="auto-download-enabled" v-model="enabled" :label="t('autoDownloadEnabled')" :disabled="changingDirectory || restarting" />
      </div>
      <div :class="$style.row">
        <div :class="$style.copy">
          <label for="auto-cleanup-enabled">{{ t('autoCleanupEnabled') }}</label>
          <span :class="$style.hint">{{ t('autoCleanupEnabledHint') }}</span>
        </div>
        <UiSwitch id="auto-cleanup-enabled" v-model="autoCleanupEnabled" :label="t('autoCleanupEnabled')" :disabled="changingDirectory || restarting" />
      </div>
      <div v-if="used !== undefined" :class="$style.usage">
        <div :class="$style.row">
          <strong>{{ t('autoDownloadUsage') }}</strong>
          <span>{{ t('autoDownloadUsageValue', { used: formatGb(used), limit: formatGb(original.max_managed_bytes) }) }}</span>
        </div>
        <progress :class="$style.progress" :value="usage" max="100" :aria-label="t('autoDownloadUsage')" />
        <p v-if="used > original.max_managed_bytes" :class="$style.hint">
          {{ t('autoDownloadLimitReached') }}
        </p>
      </div>
      <div :class="$style.capacity">
        <div :class="$style.row">
          <div :class="$style.copy">
            <label for="auto-download-budget">{{ t('autoDownloadBudget') }}</label>
            <span :class="$style.hint">{{ t('autoDownloadBudgetHint') }}</span>
          </div>
          <input id="auto-download-budget" v-model.number="budget" type="number" min="0" step="any" required :disabled="changingDirectory || restarting">
        </div>
        <div :class="$style.row">
          <div :class="$style.copy">
            <label for="auto-download-reserve">{{ t('autoDownloadReserve') }}</label>
            <span :class="$style.hint">{{ t('autoDownloadReserveHint') }}</span>
          </div>
          <input id="auto-download-reserve" v-model.number="reserve" type="number" min="0" step="any" required :disabled="changingDirectory || restarting">
        </div>
      </div>
      <div :class="$style.footer">
        <p id="auto-download-policy-status" :class="[saveFailed || !valid ? $style.error : $style.hint]" role="status">
          {{ t(!valid ? 'autoDownloadInvalid' : saveFailed ? 'autoDownloadFailed' : busy || dirty ? 'autoDownloadSaving' : 'autoDownloadAutomatic') }}
        </p>
        <div v-if="saveFailed && valid && dirty" :class="$style['directory-actions']">
          <UiButton id="retry-auto-download-policy" :disabled="busy || changingDirectory || restarting" @click="savePolicy">
            {{ t('autoDownloadRetrySave') }}
          </UiButton>
          <UiButton id="discard-auto-download-policy" :disabled="busy || changingDirectory || restarting" @click="initialize(original)">
            {{ t('autoDownloadDiscardChanges') }}
          </UiButton>
        </div>
      </div>
      <div v-if="directorySettings?.storage_directory" :class="[$style.copy, $style.directory]">
        <strong v-if="directorySettings.profile_directory"><FolderOpen :size="18" aria-hidden="true" /> {{ t('autoDownloadProfileFolder') }}</strong>
        <code v-if="directorySettings.profile_directory" :class="$style.path">{{ directorySettings.profile_directory }}</code>
        <strong>{{ t('autoDownloadFolder') }}</strong>
        <code :class="$style.path">{{ directorySettings.storage_directory }}</code>
        <p :class="$style.hint">
          {{ t('autoDownloadDirectoryHint') }}
        </p>
        <p v-if="directorySettings.legacy_audio_only" :class="$style.hint">
          {{ t('autoDownloadLegacyFolder') }}
        </p>
        <label for="auto-download-root">{{ t('autoDownloadDirectoryRoot') }}</label>
        <input id="auto-download-root" v-model="rootDraft" :class="$style['root-input']" type="text" placeholder="D:/Music" :disabled="changingDirectory || pending || restarting" @keydown.enter.prevent="saveDirectory">
        <div v-if="!pending && (directoryDirty || directorySettings.storage_root)" :class="$style['directory-actions']">
          <UiButton v-if="directoryDirty" id="change-download-directory" :disabled="changingDirectory || !valid || saveFailed || restarting" @click="saveDirectory">
            {{ t('autoDownloadDirectoryChange') }}
          </UiButton>
          <UiButton v-if="directorySettings.storage_root" variant="ghost" :disabled="changingDirectory || restarting" @click="rootDraft = ''">
            {{ t('autoDownloadDirectoryReset') }}
          </UiButton>
        </div>
        <template v-if="pending && !moveDialog">
          <p role="status" :class="$style.hint">
            {{ t('autoDownloadMigrationPending') }}
          </p>
          <code v-if="directorySettings.directory_migration_target" :class="$style.path">{{ directorySettings.directory_migration_target }}</code>
          <div :class="$style['directory-actions']">
            <UiButton id="cancel-directory-migration" :disabled="changingDirectory || restarting" @click="cancelMove">
              {{ t('autoDownloadCancelMove') }}
            </UiButton>
          </div>
        </template>
        <p v-if="directorySettings.directory_move_error || directoryError" id="directory-migration-error" :class="$style.error" role="alert">
          {{ directoryError || migrationError(directorySettings.directory_move_error ?? '') }}
        </p>
        <p v-if="directorySettings.directory_move_error" :class="$style.hint">
          {{ t('autoDownloadStagingWarning') }}
        </p>
        <div v-if="directorySettings.directory_move_error && !pending" :class="$style['directory-actions']">
          <UiButton id="cancel-directory-migration" :disabled="changingDirectory || restarting" @click="cancelMove">
            {{ t('autoDownloadCancelMove') }}
          </UiButton>
        </div>
        <p v-if="directorySettings.migration_cleanup_pending" :class="$style.hint" role="status">
          {{ t('autoDownloadMigrationWarningDescription') }}
        </p>
        <p v-if="directorySettings.storage_directory_available === false" :class="$style.error" role="alert">
          {{ t('autoDownloadFolderUnavailable') }}
        </p>
      </div>
    </form>
  </UiPanel>
  <ProfileDirectoryMoveDialog
    v-if="moveDialog" :progress="moveProgress" :ready="pending && !changingDirectory && !restarting"
    :busy="changingDirectory || restarting" :restarting="restarting" :error="directoryError"
    :source="directorySettings?.profile_directory" :target="directorySettings?.directory_migration_target || rootDraft"
    @restart="restart" @cancel="cancelMove" @close="closeMove"
  />
</template>
<style module lang="scss" src="./AutoDownloadSettings.module.scss" />
