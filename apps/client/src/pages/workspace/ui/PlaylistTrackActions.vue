<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { CatalogTrack } from '../../../shared/platform'
import { Heart } from '@lucide/vue'
import { useI18n } from 'vue-i18n'
import { TrackDownloadButton } from '../../../features/manage-downloads'
import { UiIconButton } from '../../../shared/ui'

defineProps<{
  recording: CatalogTrack
  title: string
  sourcePlayback: boolean
  audioBusy: boolean
  downloadBusy: boolean
  downloaded?: boolean
  downloading?: boolean
  like?: CatalogTrack['like']
  likeSaving: boolean
}>()
defineEmits<{ download: [track: CatalogTrack]; toggleLike: [track: CatalogTrack] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
</script>

<template>
  <div v-if="like || sourcePlayback" :class="$style['track-controls']">
    <UiIconButton v-if="like" compact data-track-row-action="like" :label="t('trackLike', { title })" :pressed="like.active" :disabled="likeSaving || like.conflict" :class="$style.like" @click="$emit('toggleLike', recording)">
      <Heart :size="18" aria-hidden="true" />
    </UiIconButton>
    <TrackDownloadButton
      v-if="sourcePlayback" :title="title" :recording-id="recording.id" row compact
      :downloaded="downloaded" :downloading="downloading" :disabled="downloaded && (audioBusy || downloadBusy)"
      @download="$emit('download', recording)"
    />
  </div>
</template>

<style module lang="scss">
.track-controls {
  display: flex;
  flex: none;
  align-items: center;
  gap: var(--space-xs);
}

.like[aria-pressed='true'] svg {
  fill: currentcolor;
}
</style>
