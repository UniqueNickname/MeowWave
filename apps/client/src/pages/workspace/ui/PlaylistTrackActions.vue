<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { CatalogTrack } from '../../../shared/platform'
import { ChevronDown, ChevronUp, Heart, X } from '@lucide/vue'
import { useI18n } from 'vue-i18n'
import { TrackDownloadButton } from '../../../features/manage-downloads'
import { UiIconButton } from '../../../shared/ui'

defineProps<{
  recording?: CatalogTrack | null
  title: string
  sourcePlayback: boolean
  audioBusy: boolean
  downloadBusy: boolean
  downloaded?: boolean
  downloading?: boolean
  like?: CatalogTrack['like']
  likeSaving: boolean
  moveUpDisabled: boolean
  moveDownDisabled: boolean
  removeDisabled: boolean
}>()
defineEmits<{ download: [track: CatalogTrack]; toggleLike: [track: CatalogTrack]; enqueue: [track: CatalogTrack]; move: [direction: -1 | 1]; remove: [] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
</script>

<template>
  <div :class="$style['edit-controls']">
    <UiIconButton compact :disabled="moveUpDisabled" :label="t('playlistMoveUp', { title })" @click="$emit('move', -1)">
      <ChevronUp :size="18" aria-hidden="true" />
    </UiIconButton>
    <UiIconButton compact :disabled="moveDownDisabled" :label="t('playlistMoveDown', { title })" @click="$emit('move', 1)">
      <ChevronDown :size="18" aria-hidden="true" />
    </UiIconButton>
    <UiIconButton compact :disabled="removeDisabled" :label="t('playlistRemoveTrack', { title })" @click="$emit('remove')">
      <X :size="18" aria-hidden="true" />
    </UiIconButton>
  </div>
  <div v-if="recording && (like || sourcePlayback)" :class="$style['track-controls']">
    <UiIconButton v-if="recording && like" compact data-track-row-action="like" :label="t('trackLike', { title })" :pressed="like.active" :disabled="likeSaving || like.conflict" :class="$style.like" @click="$emit('toggleLike', recording)">
      <Heart :size="18" aria-hidden="true" />
    </UiIconButton>
    <TrackDownloadButton
      v-if="recording && sourcePlayback" :title="title" compact
      :downloaded="downloaded" :downloading="downloading" :disabled="downloaded && (audioBusy || downloadBusy)"
      @download="$emit('download', recording)"
    />
  </div>
</template>

<style module lang="scss">
.edit-controls, .track-controls {
  display: flex;
  flex: none;
  align-items: center;
  gap: var(--space-xs);
}

@container track-list (width <= 30rem) {
  .edit-controls {
    --control-size-compact: 2rem;

    flex-wrap: wrap;
    justify-content: flex-end;
    gap: 0;
  }
}

.like[aria-pressed='true'] svg {
  fill: currentcolor;
}
</style>
