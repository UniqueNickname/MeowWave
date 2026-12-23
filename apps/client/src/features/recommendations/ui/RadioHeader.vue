<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { RecommendationStation } from '../../../shared/platform/recommendations'
import type { RadioView } from '../model/useRadioPlayback'
import { Radio } from '@lucide/vue'
import { computed, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { UiCollectionHeader } from '../../../shared/ui'
import { readRadioSeedArtwork } from '../model/radioArtwork'
import RecommendationCollage from './RecommendationCollage.vue'

const props = defineProps<{ station?: RadioView; stations?: RecommendationStation[]; requestedTitle?: string; offline?: boolean; wave?: boolean; directory?: boolean; actionsTarget?: string }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const artwork = ref<string | null>(null)
const desktop = document.documentElement.hasAttribute('data-ambient-desktop')
const kind = computed(() => props.station?.seedKind)
const redesigned = computed(() => desktop && !props.wave && kind.value !== 'wave')
const recordings = computed(() => props.station?.snapshot?.rows.flatMap(({ track }) => track.kind === 'catalog' ? [track.recording] : []) ?? [])
const meta = computed(() => {
  if (props.directory) return t('radioDirectorySubtitle')
  const seed = recordings.value.find(track => track.id === props.station?.seedId)
  const artists = seed?.artists.map(artist => artist.name).join(', ')
  const count = recordings.value.length ? t('radioTrackCount', { count: recordings.value.length }, recordings.value.length) : undefined
  return [artists, count].filter(Boolean).join(' · ')
})
const id = computed(() => props.station?.seedId)
const subtitle = computed(() => kind.value === 'wave' ? t('recommendationWaveDescription') : kind.value
  ? t(kind.value === 'recording' ? 'recommendationTrackStation' : 'recommendationArtistStation')
  : undefined)

watch([kind, id, () => props.offline, () => recordings.value.length], ([seedKind, seedId, offline, count], _, onCleanup) => {
  artwork.value = null
  if (!seedKind || seedKind === 'wave' || !seedId || redesigned.value && count) return
  let active = true
  onCleanup(() => { active = false })
  void readRadioSeedArtwork(seedKind, seedId, offline).then((image) => {
    if (active) artwork.value = image
  }).catch(() => undefined)
}, { immediate: true })
</script>

<template>
  <UiCollectionHeader
    featured :variant="redesigned ? 'recommendation' : undefined" :collage="Boolean(stations?.length)" :artwork="redesigned ? undefined : artwork"
    :label="redesigned ? (directory ? t('radioTitle') : subtitle || t('radioTitle')) : kind !== 'wave' && (station?.title || requestedTitle) ? t('radioTitle') : undefined"
    :subtitle="redesigned ? meta : subtitle"
  >
    <h1 id="workspace-heading" tabindex="-1">
      {{ redesigned && directory ? t('recommendationStations') : station?.title || requestedTitle || t('radioTitle') }}
    </h1>
    <template #fallback>
      <RecommendationCollage v-if="redesigned && recordings.length" :tracks="recordings" :seed="station?.snapshot?.stationId || station?.seedId || 'radio'" cascade="header" :offline="offline" />
      <RecommendationCollage v-else-if="stations?.length" :stations="stations" seed="radio" :cascade="redesigned ? 'header' : undefined" :offline="offline" />
      <RecommendationCollage v-else-if="redesigned" :images="artwork ? [artwork, null, null] : []" seed="radio" cascade="header" />
      <Radio v-else :size="48" aria-hidden="true" />
    </template>
    <template v-if="redesigned && (actionsTarget || $slots['collection-actions'])" #collection-actions>
      <div v-if="actionsTarget" :id="actionsTarget" />
      <slot name="collection-actions" />
    </template>
    <template v-if="redesigned && $slots.actions" #actions>
      <slot name="actions" />
    </template>
  </UiCollectionHeader>
</template>
