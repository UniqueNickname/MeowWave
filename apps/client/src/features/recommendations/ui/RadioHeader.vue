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

const props = defineProps<{ station?: RadioView; stations?: RecommendationStation[]; requestedTitle?: string; offline?: boolean }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const artwork = ref<string | null>(null)
const kind = computed(() => props.station?.seedKind)
const id = computed(() => props.station?.seedId)
const subtitle = computed(() => kind.value === 'wave' ? t('recommendationWaveDescription') : kind.value
  ? t(kind.value === 'recording' ? 'recommendationTrackStation' : 'recommendationArtistStation')
  : undefined)

watch([kind, id, () => props.offline], ([seedKind, seedId, offline], _, onCleanup) => {
  artwork.value = null
  if (!seedKind || seedKind === 'wave' || !seedId) return
  let active = true
  onCleanup(() => { active = false })
  void readRadioSeedArtwork(seedKind, seedId, offline).then((image) => {
    if (active) artwork.value = image
  }).catch(() => undefined)
}, { immediate: true })
</script>

<template>
  <UiCollectionHeader
    featured :collage="Boolean(stations?.length)" :artwork="artwork"
    :label="kind !== 'wave' && (station?.title || requestedTitle) ? t('radioTitle') : undefined"
    :subtitle="subtitle"
  >
    <h1 id="workspace-heading" tabindex="-1">
      {{ station?.title || requestedTitle || t('radioTitle') }}
    </h1>
    <template #fallback>
      <RecommendationCollage v-if="stations?.length" :stations="stations" seed="radio" />
      <Radio v-else :size="48" aria-hidden="true" />
    </template>
  </UiCollectionHeader>
</template>
