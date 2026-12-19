<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import { Check, Download, LoaderCircle } from '@lucide/vue'
import { useI18n } from 'vue-i18n'
import { UiIconButton } from '../../../shared/ui'

defineProps<{ title: string; downloaded?: boolean; downloading?: boolean; disabled?: boolean; compact?: boolean; tooltip?: string }>()
defineEmits<{ download: [] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
</script>

<template>
  <UiIconButton
    v-if="downloaded"
    :compact="compact" :label="t('trackDownloaded', { title })" :title="t('trackRemoveDownload', { title })"
    :disabled="disabled" :class="$style.downloaded" @click="$emit('download')"
  >
    <Check :size="19" aria-hidden="true" />
  </UiIconButton>
  <UiIconButton
    v-else data-track-row-action="download"
    :compact="compact" :label="t(downloading ? 'trackDownloading' : 'trackDownload', { title })"
    :title="tooltip ?? t(downloading ? 'trackDownloading' : 'trackDownload', { title })"
    :disabled="disabled" :busy="downloading" @click="$emit('download')"
  >
    <LoaderCircle v-if="downloading" :size="19" aria-hidden="true" :class="$style.spinner" />
    <Download v-else :size="19" aria-hidden="true" />
  </UiIconButton>
</template>

<style module lang="scss">
.downloaded {
  color: var(--color-accent);
  opacity: 1;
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
