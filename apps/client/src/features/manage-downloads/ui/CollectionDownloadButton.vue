<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import { Check, LoaderCircle } from '@lucide/vue'
import { computed, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { UiButton, UiIconButton, UiModal } from '../../../shared/ui'
import TrackDownloadButton from './TrackDownloadButton.vue'

const props = defineProps<{ title: string; complete?: boolean; active?: boolean; downloading?: boolean; disabled?: boolean; count?: number; total?: number }>()
const emit = defineEmits<{ download: []; cancel: [] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const opened = ref(false)
const progress = computed(() => props.count ? t(props.complete ? 'albumDownloadComplete' : props.total === undefined ? 'albumDownloadCount' : 'albumDownloadProgress', { count: props.count, total: props.total }) : undefined)

function open() {
  opened.value = true

}

function close() {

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
    :title="progress ?? t(complete ? 'trackDownloaded' : 'trackDownloading', { title })"
    @click="open"
  >
    <Check v-if="complete" :size="19" aria-hidden="true" />
    <LoaderCircle v-else :size="19" :class="$style.spinner" aria-hidden="true" />
  </UiIconButton>
  <TrackDownloadButton v-else :title="title" :tooltip="progress" :downloading="downloading" :disabled="disabled" @download="$emit('download')" />
  <UiModal :open="opened" :aria-label="t('collectionDownloadManage')" @close="close">
    <h2>{{ t('collectionDownloadManage') }}</h2>
    <p>{{ t(active ? 'collectionDownloadCancelInfo' : 'collectionDownloadCompleteInfo') }}</p>
    <p v-if="progress">
      {{ progress }}
    </p>
    <div :class="$style.actions">
      <UiButton v-if="active" @click="cancel">
        {{ t('collectionDownloadCancel') }}
      </UiButton>
      <UiButton variant="ghost" @click="close">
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
