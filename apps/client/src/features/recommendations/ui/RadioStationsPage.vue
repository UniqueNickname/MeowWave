<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { RecommendationSeed, RecommendationStation } from '../../../shared/platform/recommendations'
import { Play } from '@lucide/vue'
import { computed, onScopeDispose, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { readRecommendationStations } from '../../../shared/platform/recommendations'
import { UiButton, UiMediaGrid, UiSkeleton } from '../../../shared/ui'
import { distinctRadioStations, interleaveRadioStations } from '../model/homeStations'
import RadioHeader from './RadioHeader.vue'
import RadioStationCard from './RadioStationCard.vue'

const props = defineProps<{ enabled: boolean; offlineEnabled?: boolean; homeOnly?: boolean }>()
const emit = defineEmits<{ open: [kind: RecommendationSeed, id: string, title?: string, navigate?: boolean] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const items = ref<RecommendationStation[]>([])
const homeStations = computed(() => interleaveRadioStations(items.value))
const desktop = document.documentElement.hasAttribute('data-ambient-desktop')
const visibleStations = computed(() => props.homeOnly ? homeStations.value : distinctRadioStations(items.value))
const cached = ref(false)
const cursor = ref<string>()
const loading = ref(false)
const eligible = (station: RecommendationStation) => cached.value ? Boolean(props.offlineEnabled && station.offline_playable) : props.enabled
const latest = computed(() => [...distinctRadioStations(items.value)].filter(eligible).sort((a, b) =>
  (b.updated_at || '').localeCompare(a.updated_at || '') || a.id.localeCompare(b.id))[0])
function playLatest() {
  const station = latest.value
  if (station && eligible(station)) emit('open', station.seed_kind, station.seed_id, station.title, false)
}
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
  <RadioHeader :stations="homeStations" directory :offline="cached">
    <template v-if="desktop && latest" #collection-actions>
      <UiButton id="radio-play-latest" variant="primary" @click="playLatest">
        <Play :size="20" aria-hidden="true" /> {{ t('radioListenStation', { title: latest.title }) }}
      </UiButton>
    </template>
  </RadioHeader>
  <div :class="[$style.page, { [$style.desktop]: desktop }]" data-radio-stations>
    <UiMediaGrid :title="t(desktop ? 'radioYourStations' : 'recommendationStations')" :count="desktop ? undefined : visibleStations.length">
      <RadioStationCard
        v-for="station in visibleStations" :key="station.id" :station="station" :enabled="eligible(station)" :offline="cached"
        separate-open @open="$emit('open', station.seed_kind, station.seed_id, station.title)"
        @play="$emit('open', station.seed_kind, station.seed_id, station.title, false)"
      />
      <UiSkeleton v-if="loading && !visibleStations.length" shape="square" />
    </UiMediaGrid>
    <RadioStationCard v-if="desktop && latest" :station="latest" :enabled="eligible(latest)" :offline="cached" summary @open="$emit('open', latest.seed_kind, latest.seed_id, latest.title)" />
    <UiButton v-if="failed || (!homeOnly && cursor)" variant="ghost" :disabled="loading" @click="load(failed && !items.length)">
      {{ t(failed ? 'authRetry' : 'recommendationMore') }}
    </UiButton>
    <p v-else-if="!loading && !visibleStations.length">
      {{ t('recommendationEmptyRadio') }}
    </p>
  </div>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.page {
  padding: var(--space-md);
}

@media (width > 46rem) {
  .page.desktop {
    flex: 1 0 auto;
    min-block-size: 420px;
    padding: 19px 23px 16px;
    border: 1px solid var(--glass-border);
    border-radius: var(--radius-panel);
    background: var(--glass-fill);

    --ag-card-play-size: 42px;
    --ag-card-title-offset: 2px;
    --ag-card-play-inset: 8px;
    --ag-card-play-top: calc(100cqi - 50px);
  }

  .page.desktop > section {
    margin-block: 0 24px;
  }

  .page.desktop > section h2 {
    margin-block-end: 18px;

    @include type.text-style(title);
    @include type.text-weight(extra-bold);
  }
}
</style>
