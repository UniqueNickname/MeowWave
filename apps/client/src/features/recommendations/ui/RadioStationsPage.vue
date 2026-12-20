<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { RecommendationSeed, RecommendationStation } from '../../../shared/platform/recommendations'
import { computed, onScopeDispose, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { readRecommendationStations } from '../../../shared/platform/recommendations'
import { UiButton, UiMediaGrid, UiSkeleton } from '../../../shared/ui'
import { distinctRadioStations, interleaveRadioStations } from '../model/homeStations'
import RadioHeader from './RadioHeader.vue'
import RadioStationCard from './RadioStationCard.vue'

const props = defineProps<{ enabled: boolean; offlineEnabled?: boolean; homeOnly?: boolean }>()
defineEmits<{ open: [kind: RecommendationSeed, id: string, title?: string, navigate?: boolean] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const items = ref<RecommendationStation[]>([])
const homeStations = computed(() => interleaveRadioStations(items.value))
const visibleStations = computed(() => props.homeOnly ? homeStations.value : distinctRadioStations(items.value))
const cached = ref(false)
const cursor = ref<string>()
const loading = ref(false)
const failed = ref(false)
let disposed = false
onScopeDispose(() => { disposed = true })
async function load(reset = false) {
  if (loading.value || disposed) return
  loading.value = true
  failed.value = false
  try {
    const page = await readRecommendationStations(reset ? undefined : cursor.value)
    if (!disposed) {
      items.value = Array.from(new Map([...(reset ? [] : items.value), ...page.items].map(item => [item.id, item])).values())
      cached.value = page.cached === true
      cursor.value = page.next_cursor
    }
  } catch {
    if (!disposed) failed.value = true
  } finally {
    if (!disposed) loading.value = false
  }
}
void load(true)
</script>

<template>
  <RadioHeader :stations="homeStations" />
  <div :class="$style.page">
    <UiMediaGrid :title="t('recommendationStations')" :count="visibleStations.length">
      <RadioStationCard
        v-for="station in visibleStations" :key="station.id" :station="station" :enabled="cached ? Boolean(props.offlineEnabled && station.offline_playable) : props.enabled"
        separate-open @open="$emit('open', station.seed_kind, station.seed_id, station.title)"
        @play="$emit('open', station.seed_kind, station.seed_id, station.title, false)"
      />
      <UiSkeleton v-if="loading && !visibleStations.length" shape="square" />
    </UiMediaGrid>
    <UiButton v-if="failed || (!homeOnly && cursor)" variant="ghost" :disabled="loading" @click="load(failed && !items.length)">
      {{ t(failed ? 'authRetry' : 'recommendationMore') }}
    </UiButton>
    <p v-else-if="!loading && !visibleStations.length">
      {{ t('recommendationEmptyRadio') }}
    </p>
  </div>
</template>

<style module lang="scss">
.page {
  padding: var(--space-md);
}
</style>
