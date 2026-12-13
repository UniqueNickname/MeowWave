<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import { Check, LoaderCircle } from '@lucide/vue'
import { nextTick, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { UiButton, UiIconButton } from '../../../shared/ui'
import TrackDownloadButton from './TrackDownloadButton.vue'

const props = defineProps<{ title: string; complete?: boolean; active?: boolean; downloading?: boolean; disabled?: boolean }>()
const emit = defineEmits<{ download: []; cancel: [] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const opened = ref(false)
const dialog = ref<HTMLDialogElement>()

async function open() {
  opened.value = true
  await nextTick()
  if (dialog.value?.showModal) dialog.value.showModal()
  else dialog.value?.setAttribute('open', '')
}

function close() {
  dialog.value?.close?.()
  opened.value = false
}

function cancel() {
  if (props.active) emit('cancel')
  close()
}
</script>

<template>
  <UiIconButton
    v-if="complete || active" :label="t(complete ? 'trackDownloaded' : 'trackDownloading', { title })"
    @click="open"
  >
    <Check v-if="complete" :size="19" aria-hidden="true" />
    <LoaderCircle v-else :size="19" :class="$style.spinner" aria-hidden="true" />
  </UiIconButton>
  <TrackDownloadButton v-else :title="title" :downloading="downloading" :disabled="disabled" @download="$emit('download')" />
  <dialog v-if="opened" ref="dialog" :class="$style.dialog" :aria-label="t('collectionDownloadManage')" @cancel.prevent="close">
    <h2>{{ t('collectionDownloadManage') }}</h2>
    <p>{{ t(active ? 'collectionDownloadCancelInfo' : 'collectionDownloadCompleteInfo') }}</p>
    <div :class="$style.actions">
      <UiButton v-if="active" @click="cancel">{{ t('collectionDownloadCancel') }}</UiButton>
      <UiButton variant="ghost" @click="close">{{ t('playlistCancel') }}</UiButton>
    </div>
  </dialog>
</template>

<style module lang="scss">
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
