<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { AutoDownloadPolicy, DirectoryProgress, LyricsLibraryStatus } from '../../../shared/platform/downloads'
import { computed, onMounted, onUnmounted, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { useRouter } from 'vue-router'
import { readAutoDownloadPolicy, readLyricsLibraryStatus, retryMissingLyrics, setAutoDownloadPolicy, setDownloadDirectory } from '../../../shared/platform/downloads'
import { notify, UiButton, UiPanel, UiSwitch } from '../../../shared/ui'
import DirectoryMigrationDialog from './DirectoryMigrationDialog.vue'

const { t, locale } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const original = ref<AutoDownloadPolicy>()
const enabled = ref(false)
const autoCleanupEnabled = ref(true)
const budget = ref<number | string>(0)
const reserve = ref<number | string>(0)
const used = ref<number>()
const directory = ref('')
const directoryAvailable = ref(true)
const storageRoot = ref<string | null>(null)
const rootDraft = ref('')
const changingDirectory = ref(false)
const router = useRouter()
const removeNavigationGuard = router.beforeEach(() => !changingDirectory.value)
const migrationState = ref<'moving' | 'done' | 'warning' | 'error'>()
const migrationProgress = ref<DirectoryProgress>()
const migrationError = ref('')
const migrationSource = ref('')
const migrationTarget = ref('')
const busy = ref(false)
const lyricsStatus = ref<LyricsLibraryStatus>()
const lyricsRetrying = ref(false)
const lyricsChecked = computed(() => (lyricsStatus.value?.found ?? 0) + (lyricsStatus.value?.missing ?? 0))
const gb = 1000000000
const mb = 1000000
const maxBytes = 1099511627776
let disposed = false
let timer: ReturnType<typeof setInterval> | undefined
let refreshing = false

function rounded(bytes: number, unit: number) {
  return Math.round(bytes / unit * 100) / 100
}

function bytes(value: number | string, unit: number, saved: number) {
  if (typeof value !== 'number' || !Number.isFinite(value)) return -1
  // Preserve the exact existing binary-unit defaults until the user edits them.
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
const dirty = computed(() => Boolean(draft.value && original.value && (
  draft.value.enabled !== original.value.enabled
  || draft.value.auto_cleanup_enabled !== original.value.auto_cleanup_enabled
  || draft.value.max_managed_bytes !== original.value.max_managed_bytes
  || draft.value.reserve_free_bytes !== original.value.reserve_free_bytes
)))
const directoryDirty = computed(() => rootDraft.value.trim() !== (storageRoot.value ?? ''))
const usage = computed(() => {
  const max = original.value?.max_managed_bytes ?? 0
  return max > 0 ? Math.min(100, (used.value ?? 0) / max * 100) : (used.value ? 100 : 0)
})

function formatGb(value: number) {
  return new Intl.NumberFormat(locale.value, { maximumFractionDigits: 2 }).format(value / gb)
}

function apply(policy: AutoDownloadPolicy) {
  original.value = policy
  enabled.value = policy.enabled
  autoCleanupEnabled.value = policy.auto_cleanup_enabled
  budget.value = rounded(policy.max_managed_bytes, gb)
  reserve.value = rounded(policy.reserve_free_bytes, mb)
}

async function refresh() {
  if (refreshing || changingDirectory.value) return
  refreshing = true
  try {
    const policy = await readAutoDownloadPolicy()
    if (!policy || disposed || changingDirectory.value) return
    const initial = !original.value
    if (initial) apply(policy)
    used.value = typeof policy.used_bytes === 'number' ? policy.used_bytes : undefined
    directory.value = policy.storage_directory ?? ''
    directoryAvailable.value = policy.storage_directory_available !== false
    storageRoot.value = policy.storage_root ?? null
    if (initial) rootDraft.value = storageRoot.value ?? ''
    const status = await readLyricsLibraryStatus().catch(() => undefined)
    if (!disposed) lyricsStatus.value = status
  } catch {
    // No native download runtime or active local profile.
  } finally {
    refreshing = false
  }
}

onMounted(() => {
  void refresh()
  timer = setInterval(refresh, 5000)
})
onUnmounted(() => {
  disposed = true
  clearInterval(timer)
  removeNavigationGuard()
})

async function saveDirectory(root: string | null) {
  if (busy.value || changingDirectory.value || root === storageRoot.value) return
  changingDirectory.value = true
  migrationSource.value = directory.value
  migrationTarget.value = root ?? t('autoDownloadDirectoryReset')
  migrationProgress.value = undefined
  migrationError.value = ''
  migrationState.value = 'moving'
  try {
    const policy = await setDownloadDirectory(root, (progress) => {
      migrationProgress.value = progress
    })
    if (disposed) return
    directory.value = policy.storage_directory
    directoryAvailable.value = policy.storage_directory_available
    storageRoot.value = policy.storage_root
    rootDraft.value = policy.storage_root ?? ''
    used.value = policy.used_bytes
    migrationTarget.value = policy.storage_directory
    migrationState.value = policy.migration_cleanup_pending ? 'warning' : 'done'
  } catch (error) {
    if (!disposed) {
      migrationError.value = t(error === 'DOWNLOAD_DIRECTORY_NOT_EMPTY'
        ? 'autoDownloadDirectoryNotEmpty'
        : error === 'DOWNLOAD_BUSY'
          ? 'autoDownloadDirectoryBusy'
          : error === 'DOWNLOAD_DIRECTORY_INVALID'
            ? 'autoDownloadDirectoryInvalid'
            : 'autoDownloadMigrationFailed')
      migrationState.value = 'error'
    }
  } finally {
    changingDirectory.value = false
  }
}

async function retryLyrics() {
  if (lyricsRetrying.value) return
  lyricsRetrying.value = true
  try {
    await retryMissingLyrics()
    void refresh()
  } catch {
    if (!disposed) notify.error(t('lyricsLibraryRetryFailed'))
  } finally {
    lyricsRetrying.value = false
  }
}

async function save() {
  if (busy.value || changingDirectory.value || !valid.value || !dirty.value || !draft.value) return
  busy.value = true
  try {
    const policy = await setAutoDownloadPolicy(draft.value)
    if (disposed) return
    apply(policy)
    notify.success(t('autoDownloadSaved'))
    void refresh()
  } catch {
    if (!disposed) notify.error(t('autoDownloadFailed'))
  } finally {
    busy.value = false
  }
}
</script>

<template>
  <UiPanel v-if="original" aria-labelledby="auto-download-heading">
    <h2 id="auto-download-heading">
      {{ t('autoDownloadTitle') }}
    </h2>
    <p :class="$style.hint">
      {{ t('autoDownloadDescription') }}
    </p>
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
    <form :class="$style.form" @submit.prevent="save">
      <div :class="$style.row">
        <div :class="$style.copy">
          <label for="auto-download-enabled">{{ t('autoDownloadEnabled') }}</label>
          <span :class="$style.hint">{{ t('autoDownloadEnabledHint') }}</span>
        </div>
        <UiSwitch id="auto-download-enabled" v-model="enabled" :label="t('autoDownloadEnabled')" :disabled="busy" />
      </div>
      <div :class="$style.row">
        <div :class="$style.copy">
          <label for="auto-cleanup-enabled">{{ t('autoCleanupEnabled') }}</label>
          <span :class="$style.hint">{{ t('autoCleanupEnabledHint') }}</span>
        </div>
        <UiSwitch id="auto-cleanup-enabled" v-model="autoCleanupEnabled" :label="t('autoCleanupEnabled')" :disabled="busy || changingDirectory" />
      </div>
      <div :class="$style.row">
        <div :class="$style.copy">
          <label for="auto-download-budget">{{ t('autoDownloadBudget') }}</label>
          <span :class="$style.hint">{{ t('autoDownloadBudgetHint') }}</span>
        </div>
        <input id="auto-download-budget" v-model.number="budget" type="number" min="0" step="any" required :disabled="busy">
      </div>
      <div :class="$style.row">
        <div :class="$style.copy">
          <label for="auto-download-reserve">{{ t('autoDownloadReserve') }}</label>
          <span :class="$style.hint">{{ t('autoDownloadReserveHint') }}</span>
        </div>
        <input id="auto-download-reserve" v-model.number="reserve" type="number" min="0" step="any" required :disabled="busy">
      </div>
      <div v-if="directory" :class="$style.copy">
        <strong>{{ t('autoDownloadFolder') }}</strong>
        <code :class="$style.path">{{ directory }}</code>
        <p :class="$style.hint">
          {{ t('autoDownloadDirectoryHint') }}
        </p>
        <label for="auto-download-root">{{ t('autoDownloadDirectoryRoot') }}</label>
        <input id="auto-download-root" v-model="rootDraft" :class="$style['root-input']" type="text" placeholder="D:/Music" :disabled="busy || changingDirectory" @keydown.enter.prevent="directoryDirty && saveDirectory(rootDraft.trim() || null)">
        <div v-if="directoryDirty" :class="$style['directory-actions']">
          <UiButton id="change-download-directory" :disabled="busy || changingDirectory" @click="saveDirectory(rootDraft.trim() || null)">
            {{ t('autoDownloadDirectoryChange') }}
          </UiButton>
        </div>
        <p v-if="!directoryAvailable" :class="$style.error" role="alert">
          {{ t('autoDownloadFolderUnavailable') }}
        </p>
      </div>
      <div v-if="dirty" :class="$style.footer">
        <UiButton id="save-auto-download" type="submit" variant="primary" :disabled="busy || changingDirectory || !valid || !dirty">
          {{ t('autoDownloadSave') }}
        </UiButton>
      </div>
    </form>
  </UiPanel>
  <UiPanel v-if="lyricsStatus" aria-labelledby="lyrics-library-heading">
    <h2 id="lyrics-library-heading">
      {{ t('lyricsLibraryTitle') }}
    </h2>
    <div :class="$style.usage">
      <div :class="$style.row">
        <span>{{ t('lyricsLibraryFound') }}</span><strong>{{ lyricsStatus.found }}</strong>
      </div>
      <div :class="$style.row">
        <span>{{ t('lyricsLibraryMissing') }}</span><strong>{{ lyricsStatus.missing }}</strong>
      </div>
      <div :class="$style.row">
        <span>{{ t('lyricsLibraryPending') }}</span><strong>{{ lyricsStatus.pending }}</strong>
      </div>
      <progress v-if="lyricsStatus.total" :class="$style.progress" :value="lyricsChecked" :max="lyricsStatus.total" :aria-label="t('lyricsLibraryTitle')" />
      <p :class="$style.hint">
        {{ t('lyricsLibraryProgress', { checked: lyricsChecked, total: lyricsStatus.total }) }}
      </p>
      <UiButton :disabled="lyricsRetrying || !lyricsStatus.total" @click="retryLyrics">
        {{ t('lyricsLibraryRetry') }}
      </UiButton>
    </div>
  </UiPanel>
  <DirectoryMigrationDialog
    v-if="migrationState"
    :state="migrationState"
    :progress="migrationProgress"
    :source="migrationSource"
    :target="migrationTarget"
    :error="migrationError"
    @close="migrationState = undefined"
  />
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.form, .usage, .copy {
  display: grid;
  gap: var(--space-sm);
}

.form {
  gap: var(--space-lg);
  margin-block-start: var(--space-lg);
}

.usage {
  padding: var(--space-md);
  margin-block-start: var(--space-md);
  border: var(--border-width) solid var(--color-panel-border);
  border-radius: var(--radius-control);
  background: var(--color-field);
}

.row {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  justify-content: space-between;
  gap: var(--space-md);
}

.copy {
  flex: 1;
  min-inline-size: min(100%, 12rem);
}

.hint {
  margin: 0;
  color: var(--color-text-secondary);

  @include type.text-style(secondary);
}

.progress {
  appearance: none;
  inline-size: 100%;
  block-size: 0.5rem;
  overflow: hidden;
  border: 0;
  border-radius: var(--radius-pill);
  background: var(--color-hover);
  color: var(--color-accent);
}

.progress::-webkit-progress-bar {
  background: var(--color-hover);
}

.progress::-webkit-progress-value {
  border-radius: var(--radius-pill);
  background: var(--color-accent);
}

.progress::-moz-progress-bar {
  border-radius: var(--radius-pill);
  background: var(--color-accent);
}

.form input[type='number'] {
  min-inline-size: 0;
  inline-size: 8rem;
  min-block-size: var(--control-size);
  padding: var(--space-sm);
  border: var(--border-width) solid var(--color-border);
  border-radius: var(--radius-control);
  color: var(--color-text-primary);
  background: var(--color-field);

  @include type.text-inherit;
}

.form input[type='number']:focus {
  border-color: var(--color-focus);
  outline: none;
}

.path {
  display: block;
  padding: var(--space-sm);
  border-radius: var(--radius-control);
  background: var(--color-field);
  color: var(--color-text-secondary);
  overflow-wrap: anywhere;
  user-select: all;
}

.root-input {
  inline-size: 100%;
  min-block-size: var(--control-size);
  padding: var(--space-sm);
  border: var(--border-width) solid var(--color-border);
  border-radius: var(--radius-control);
  background: var(--color-field);
  color: var(--color-text-primary);

  @include type.text-inherit;
}

.directory-actions {
  display: flex;
  flex-wrap: wrap;
  justify-content: center;
  gap: var(--space-sm);
}

.footer {
  display: grid;
  justify-items: center;
  gap: var(--space-sm);
}

.error {
  color: var(--color-error);
}
</style>
