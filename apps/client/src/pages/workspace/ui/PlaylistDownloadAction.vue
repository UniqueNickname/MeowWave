<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { PlaylistItem } from '../../../shared/platform'
import { Check, Download, LoaderCircle } from '@lucide/vue'
import { computed, onScopeDispose, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { readPlaylistDownloadEnabled, setPlaylistDownloadEnabled } from '../../../shared/platform/downloads'
import { notify, UiButton, UiIconButton, UiModal } from '../../../shared/ui'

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
const optionsOpen = ref(false)
let generation = 0
onScopeDispose(() => { generation++ })

const ids = computed(() => new Set((props.complete ?? props.items).flatMap(item => item.recording ? [item.recording.id] : [])))
const count = computed(() => Array.from(ids.value).filter(id => props.downloadedIds?.has(id)).length)
const total = computed(() => props.complete?.every(item => item.recording) ? ids.value.size : undefined)
const downloaded = computed(() => total.value !== undefined && total.value > 0 && count.value === total.value)
const downloading = computed(() => Array.from(ids.value).some(id => props.pendingIds?.has(id)))
const progress = computed(() => count.value
  ? t(downloaded.value ? 'playlistDownloadComplete' : total.value === undefined ? 'albumDownloadCount' : 'albumDownloadProgress', { count: count.value, total: total.value })
  : undefined)
const tooltip = computed(() => [progress.value, enabled.value ? t('playlistDownloadEnabled') : undefined].filter(Boolean).join(' · ')
  || t(downloading.value ? 'trackDownloading' : 'trackDownload', { title: props.title }))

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

  } else {
    await change(true)
  }
}

function close() {

  optionsOpen.value = false
}
</script>

<template>
  <UiIconButton
    id="playlist-download" :label="t(downloaded ? 'trackDownloaded' : downloading ? 'trackDownloading' : 'trackDownload', { title })"
    :title="tooltip" :disabled="disabled || !loaded || saving" :pressed="enabled" @click="action"
  >
    <Check v-if="downloaded" :size="19" aria-hidden="true" />
    <LoaderCircle v-else-if="downloading" :size="19" :class="$style.spinner" aria-hidden="true" />
    <Download v-else :size="19" aria-hidden="true" />
  </UiIconButton>
  <UiModal :open="optionsOpen" :dismissible="!saving" :aria-label="t('playlistDownloadManage')" @close="close">
    <h2>{{ t('playlistDownloadManage') }}</h2>
    <p>{{ t(enabled ? 'playlistDownloadDisableInfo' : 'playlistDownloadEnableInfo') }}</p>
    <p v-if="progress">
      {{ progress }}
    </p>
    <div :class="$style.actions">
      <UiButton :disabled="saving" @click="change(!enabled)">
        {{ t(enabled ? 'playlistDownloadDisable' : 'playlistDownloadEnable') }}
      </UiButton>
      <UiButton variant="ghost" :disabled="saving" @click="close">
        {{ t('playlistCancel') }}
      </UiButton>
    </div>
  </UiModal>
</template>

<style module lang="scss">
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
