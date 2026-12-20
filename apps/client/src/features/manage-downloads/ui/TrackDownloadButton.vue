<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { DownloadFileDetails } from '../../../shared/platform/downloads'
import { Check, Download, LoaderCircle } from '@lucide/vue'
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { UiIconButton } from '../../../shared/ui'

import { downloadAudioQuality } from '../model/downloadAudioQuality'
import { useDownloadAudioForRow } from '../model/useDownloadInventory'

const props = defineProps<{
  title: string
  downloaded?: boolean
  downloading?: boolean
  disabled?: boolean
  compact?: boolean
  tooltip?: string
  row?: boolean
  recordingId?: string
  audio?: DownloadFileDetails['audio']
}>()
defineEmits<{ download: [] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const audioForRow = useDownloadAudioForRow()
const quality = computed(() => props.row && props.downloaded
  ? downloadAudioQuality(props.audio ?? audioForRow(props.recordingId))
  : undefined)
const badge = computed(() => quality.value?.kbps
  ? `${quality.value.format} ${quality.value.kbps}`
  : quality.value?.format)
const spokenQuality = computed(() => quality.value?.kbps
  ? `${quality.value.format}, ${t('fileSource.kbps', { value: quality.value.kbps })}`
  : quality.value?.format)
const downloadedLabel = computed(() => t('trackDownloaded', { title: props.title })
  + (spokenQuality.value ? `: ${spokenQuality.value}` : ''))
const removeTooltip = computed(() => (spokenQuality.value
  ? `${t('trackDownloadedQuality', { quality: spokenQuality.value })} · `
  : '') + t('trackRemoveDownload', { title: props.title }))
</script>

<template>
  <UiIconButton
    v-if="downloaded"
    :compact="compact" :label="downloadedLabel" :title="removeTooltip"
    :data-track-download-row="row || undefined" :disabled="disabled"
    :class="[$style.downloaded, { [$style.row]: row }]" @click="$emit('download')"
  >
    <span v-if="badge" data-track-download-quality :class="$style.quality" aria-hidden="true">{{ badge }}</span>
    <Check v-else :size="19" aria-hidden="true" />
  </UiIconButton>
  <UiIconButton
    v-else data-track-row-action="download"
    :data-track-download-row="row || undefined" :class="{ [$style.row]: row }"
    :compact="compact" :label="t(downloading ? 'trackDownloading' : 'trackDownload', { title })"
    :title="tooltip ?? t(downloading ? 'trackDownloading' : 'trackDownload', { title })"
    :disabled="disabled" :busy="downloading" @click="$emit('download')"
  >
    <LoaderCircle v-if="downloading" :size="19" aria-hidden="true" :class="$style.spinner" />
    <Download v-else :size="19" aria-hidden="true" />
  </UiIconButton>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.row[data-track-download-row] {
  inline-size: var(--track-download-row-size, 4.125rem);
}

.quality {
  white-space: nowrap;

  @include type.text-style(compact);
  @include type.text-weight(semibold);
  @include type.text-tabular;
}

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
