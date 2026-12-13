<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { RecommendationSeed, RecommendationStation } from '../../../shared/platform/recommendations'
import { onScopeDispose, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { readRecommendationStations } from '../../../shared/platform/recommendations'
import { UiButton, UiMediaGrid, UiSkeleton } from '../../../shared/ui'
import RadioStationCard from './RadioStationCard.vue'

const props = defineProps<{ enabled: boolean }>()
defineEmits<{ open: [kind: RecommendationSeed, id: string, title?: string, navigate?: boolean] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const items = ref<RecommendationStation[]>([])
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
  <div :class="$style.page">
    <UiMediaGrid :title="t('recommendationStations')" :count="items.length">
      <RadioStationCard
        v-for="station in items" :key="station.id" :station="station" :enabled="props.enabled"
        @play="$emit('open', station.seed_kind, station.seed_id, station.title, true)"
      />
      <UiSkeleton v-if="loading && !items.length" shape="square" />
    </UiMediaGrid>
    <UiButton v-if="failed || cursor" variant="ghost" :disabled="loading" @click="load(failed && !items.length)">
      {{ t(failed ? 'authRetry' : 'recommendationMore') }}
    </UiButton>
    <p v-else-if="!loading && !items.length">{{ t('recommendationEmptyCollection') }}</p>
  </div>
</template>

<style module lang="scss">
.page {
  padding: var(--space-md);
}
</style>
