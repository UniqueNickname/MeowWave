<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { DownloadFileDetails } from '../../../shared/platform/downloads'
import { Check, Download, LoaderCircle } from '@lucide/vue'
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { UiIconButton } from '../../../shared/ui'

import { downloadAudioQuality } from '../model/downloadAudioQuality'
import { downloadQualityRating } from '../model/downloadQualityRating'
import { useDownloadAudioForRow } from '../model/useDownloadInventory'

const props = defineProps<{
  title: string
  downloaded?: boolean
  downloading?: boolean
  disabled?: boolean
  // Opening the management dialog is not a download operation.
  manageDisabled?: boolean
  compact?: boolean
  tooltip?: string
  row?: boolean
  recordingId?: string
  audio?: DownloadFileDetails['audio']
}>()
defineEmits<{ download: [] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const audioForRow = useDownloadAudioForRow()
const rowAudio = computed(() => props.row && props.downloaded
  ? props.audio ?? audioForRow(props.recordingId)
  : undefined)
const quality = computed(() => downloadAudioQuality(rowAudio.value))
const rating = computed(() => quality.value && downloadQualityRating(quality.value, rowAudio.value))
const badge = computed(() => quality.value?.kbps
  ? `${quality.value.format} ${quality.value.kbps}`
  : quality.value?.format)
const spokenQuality = computed(() => quality.value?.kbps
  ? `${quality.value.format}, ${t('fileSource.kbps', { value: quality.value.kbps })}`
  : quality.value?.format)
const downloadedLabel = computed(() => t('trackDownloaded', { title: props.title })
  + (spokenQuality.value ? `: ${spokenQuality.value}` : ''))
const downloadedTooltip = computed(() => props.row
  ? rating.value ? t(`downloadQuality.${rating.value.rating}`) : ''
  : t('trackManageDownload', { title: props.title }))
</script>

<template>
  <UiIconButton
    v-if="downloaded"
    :compact="compact" :label="downloadedLabel" :title="downloadedTooltip"
    :data-track-download-row="row || undefined" :disabled="manageDisabled"
    :class="[$style.downloaded, { [$style.row]: row }]" @click="$emit('download')"
  >
    <span v-if="badge" data-track-download-quality :data-quality-tone="rating?.tone" :class="$style.quality" aria-hidden="true">{{ badge }}</span>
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
  padding: 0.125rem 0.375rem;
  white-space: nowrap;

  @include type.text-style(compact);
  @include type.text-weight(semibold);
  @include type.text-tabular;
}

// Center pixels from the reference swatches, intentionally independent of theme.
.quality[data-quality-tone='purple'] {
  --download-quality-color: #8465c0;
}

.quality[data-quality-tone='green'] {
  --download-quality-color: #59d893;
}

.quality[data-quality-tone='yellow'] {
  --download-quality-color: #edbd4b;
}

.quality[data-quality-tone='orange'] {
  --download-quality-color: #fc8349;
}

.quality[data-quality-tone='red'] {
  --download-quality-color: #e64156;
}

@mixin rated-badge {
  color: var(--download-quality-color);

  // A fixed backing ensures the same light colors remain readable on Light.
  background-color: #08080a;
  border-radius: var(--radius-control);
}

.row:focus-visible .quality[data-quality-tone] {
  @include rated-badge;
}

@media (hover: hover) and (pointer: fine) {
  :global([data-track-row]:hover) .quality[data-quality-tone] {
    @include rated-badge;
  }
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
