<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { PlaylistItem } from '../../../shared/platform'
import { Check, Download, LoaderCircle } from '@lucide/vue'
import { computed, nextTick, onScopeDispose, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { readPlaylistDownloadEnabled, setPlaylistDownloadEnabled } from '../../../shared/platform/downloads'
import { notify, UiButton, UiIconButton } from '../../../shared/ui'

const props = defineProps<{
  playlistId: string
  title: string
  items: readonly PlaylistItem[]
  complete?: readonly PlaylistItem[]
  remaining: boolean
  disabled: boolean
  downloadedIds?: ReadonlySet<string>
  pendingIds?: ReadonlySet<string>
  updateLibrary: () => Promise<void>
}>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const enabled = ref(false)
const loaded = ref(false)
const saving = ref(false)
const dialog = ref<HTMLDialogElement>()
const optionsOpen = ref(false)
let generation = 0
onScopeDispose(() => { generation++ })

const ids = computed(() => new Set((props.complete ?? props.items).flatMap(item => item.recording ? [item.recording.id] : [])))
const count = computed(() => Array.from(ids.value).filter(id => props.downloadedIds?.has(id)).length)
const total = computed(() => props.complete?.every(item => item.recording) ? ids.value.size : undefined)
const downloaded = computed(() => total.value !== undefined && total.value > 0 && count.value === total.value)
const downloading = computed(() => Array.from(ids.value).some(id => props.pendingIds?.has(id)))

watch(() => props.playlistId, async (id) => {
  const request = ++generation
  loaded.value = false
  enabled.value = false
  try {
    const value = await readPlaylistDownloadEnabled(id)
    if (request === generation) enabled.value = value === true
  } catch {
    // The explicit action can retry against the current profile.
  } finally {
    if (request === generation) loaded.value = true
  }
}, { immediate: true })

async function change(next: boolean) {
  if (saving.value || !loaded.value || next === enabled.value) return
  const request = generation
  const id = props.playlistId
  saving.value = true
  try {
    let value: boolean
    try {
      value = await setPlaylistDownloadEnabled(id, next)
    } catch (reason) {
      // A newly created/remote playlist may not have reached the local
      // projection yet. Refresh once, then retry only in the same profile.
      if (!next || reason !== 'AUDIO_PROFILE_UNAVAILABLE') throw reason
      await props.updateLibrary()
      if (request !== generation) return
      value = await setPlaylistDownloadEnabled(id, next)
    }
    if (request === generation) {
      enabled.value = value
      close()
    }
  } catch {
    if (request === generation) notify.error(t('playlistDownloadChangeFailed'))
  } finally {
    if (request === generation) saving.value = false
  }
}

async function action() {
  if (enabled.value || downloaded.value || downloading.value) {
    optionsOpen.value = true
    await nextTick()
    if (dialog.value?.showModal) dialog.value.showModal()
    else dialog.value?.setAttribute('open', '')
  } else {
    await change(true)
  }
}

function close() {
  dialog.value?.close?.()
  optionsOpen.value = false
}
</script>

<template>
  <UiIconButton
    id="playlist-download" :label="t(downloaded ? 'trackDownloaded' : downloading ? 'trackDownloading' : 'trackDownload', { title })"
    :disabled="disabled || !loaded || saving" :pressed="enabled" @click="action"
  >
    <Check v-if="downloaded" :size="19" aria-hidden="true" />
    <LoaderCircle v-else-if="downloading" :size="19" :class="$style.spinner" aria-hidden="true" />
    <Download v-else :size="19" aria-hidden="true" />
  </UiIconButton>
  <span v-if="count" :class="$style.progress" role="status">
    {{ downloaded ? t('playlistDownloadComplete') : total === undefined ? t('albumDownloadCount', { count }) : t('albumDownloadProgress', { count, total }) }}
  </span>
  <span v-if="enabled" :class="$style.progress" role="status">{{ t('playlistDownloadEnabled') }}</span>
  <dialog v-if="optionsOpen" ref="dialog" :class="$style.dialog" :aria-label="t('playlistDownloadManage')" @cancel.prevent="close">
    <h2>{{ t('playlistDownloadManage') }}</h2>
    <p>{{ t(enabled ? 'playlistDownloadDisableInfo' : 'playlistDownloadEnableInfo') }}</p>
    <div :class="$style.actions">
      <UiButton :disabled="saving" @click="change(!enabled)">{{ t(enabled ? 'playlistDownloadDisable' : 'playlistDownloadEnable') }}</UiButton>
      <UiButton variant="ghost" :disabled="saving" @click="close">{{ t('playlistCancel') }}</UiButton>
    </div>
  </dialog>
</template>

<style module lang="scss">
.progress {
  color: var(--color-text-secondary);
  font-size: 0.8125rem;
  font-variant-numeric: tabular-nums;
}

.dialog {
  inline-size: min(28rem, calc(100% - 2rem));
  padding: var(--space-md);
  border: var(--border-width) solid var(--color-panel-border);
  border-radius: var(--radius-panel);
  background: var(--color-elevated);
  color: var(--color-text-primary);
}

.dialog::backdrop {
  background: rgb(0 0 0 / 60%);
}

.actions {
  display: flex;
  flex-wrap: wrap;
  gap: var(--space-sm);
}

.spinner {
  animation: spin 1s linear infinite;
}

@keyframes spin {
  to {
    transform: rotate(360deg);
  }
}

@media (prefers-reduced-motion: reduce) {
  .spinner {
    animation: none;
  }
}
</style>
