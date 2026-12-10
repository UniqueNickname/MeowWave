<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { CatalogTrack } from '../../../shared/platform'
import { ChevronDown, ChevronUp, Download, Headphones, Heart, ListPlus, X } from '@lucide/vue'
import { useI18n } from 'vue-i18n'
import { UiIconButton } from '../../../shared/ui'

defineProps<{
  recording?: CatalogTrack | null
  title: string
  sourcePlayback: boolean
  audioBusy: boolean
  downloadBusy: boolean
  like?: CatalogTrack['like']
  likeSaving: boolean
  moveUpDisabled: boolean
  moveDownDisabled: boolean
  removeDisabled: boolean
}>()
defineEmits<{ sources: [track: CatalogTrack]; download: [track: CatalogTrack]; toggleLike: [track: CatalogTrack]; enqueue: [track: CatalogTrack]; move: [direction: -1 | 1]; remove: [] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
</script>

<template>
  <UiIconButton v-if="recording && like" compact :label="t('trackLike', { title })" :pressed="like.active" :disabled="likeSaving || like.conflict" :class="$style.like" @click="$emit('toggleLike', recording)">
    <Heart :size="18" aria-hidden="true" />
  </UiIconButton>
  <UiIconButton v-if="recording && sourcePlayback" compact :label="t('trackDownload', { title })" :disabled="audioBusy || downloadBusy" @click="$emit('download', recording)">
    <Download :size="18" aria-hidden="true" />
  </UiIconButton>
  <UiIconButton v-if="recording && sourcePlayback" compact :label="t('musicSourcesFor', { title })" :disabled="audioBusy || downloadBusy" @click="$emit('sources', recording)">
    <Headphones :size="18" aria-hidden="true" />
  </UiIconButton>
  <UiIconButton v-if="recording" compact :label="t('queueAddTrack', { title })" @click="$emit('enqueue', recording)">
    <ListPlus :size="18" aria-hidden="true" />
  </UiIconButton>
  <UiIconButton compact :disabled="moveUpDisabled" :label="t('playlistMoveUp', { title })" @click="$emit('move', -1)">
    <ChevronUp :size="18" aria-hidden="true" />
  </UiIconButton>
  <UiIconButton compact :disabled="moveDownDisabled" :label="t('playlistMoveDown', { title })" @click="$emit('move', 1)">
    <ChevronDown :size="18" aria-hidden="true" />
  </UiIconButton>
  <UiIconButton compact :disabled="removeDisabled" :label="t('playlistRemoveTrack', { title })" @click="$emit('remove')">
    <X :size="18" aria-hidden="true" />
  </UiIconButton>
</template>

<style module lang="scss">
.like[aria-pressed='true'] svg {
  fill: currentcolor;
}
</style>
