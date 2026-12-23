<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { CatalogTrack } from '../../../shared/platform'
import type { RecommendationCollection } from '../../../shared/platform/recommendations'
import { ChevronRight } from '@lucide/vue'
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { dailyMixWeekday, mixArtists, mixCounts } from '../model/dailyMixSummary'
import DailyMixCollage from './DailyMixCollage.vue'

const props = defineProps<{ collection: RecommendationCollection; tracks: CatalogTrack[] }>()
defineEmits<{ open: [] }>()
const { t, locale } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const names = computed(() => mixArtists(props.tracks))
const summary = computed(() => {
  const first = names.value.slice(0, 3).join(', ')
  return names.value.length > 3 ? t('recommendationMixArtists', { artists: first }) : first
})
const counts = computed(() => mixCounts(props.collection, props.tracks.length))
const title = computed(() => {
  const day = dailyMixWeekday(props.collection, locale.value)
  return day ? t('recommendationMixDay', { day }) : t('recommendationDailyMix')
})
</script>

<template>
  <button type="button" data-daily-mix-card :class="$style.card" :title="[title, summary, t('recommendationTrackCount', { count: tracks.length })].filter(Boolean).join(' · ')" @click="$emit('open')">
    <DailyMixCollage :id="collection.id" compact :collection="collection" :tracks="tracks" />
    <span :class="$style.info">
      <span :class="$style.label">{{ t('recommendationDailyMix') }}</span>
      <strong>{{ title }}</strong>
      <span v-if="summary || counts" :class="$style.summary">
        {{ [summary, counts ? t('recommendationMixCounts', { familiar: counts.familiar, fresh: counts.fresh }) : ''].filter(Boolean).join(' · ') }}
      </span>
      <span :class="$style.count">{{ t('recommendationTrackCount', { count: tracks.length }) }}</span>
    </span>
    <ChevronRight :size="20" :class="$style.arrow" aria-hidden="true" />
  </button>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.card {
  display: grid;
  grid-template-columns: auto minmax(0, 1fr) auto;
  align-items: center;
  gap: var(--space-sm);
  inline-size: 100%;
  padding: var(--space-md);
  border: var(--border-width) solid var(--glass-border);
  border-radius: var(--radius-panel);
  background: var(--glass-fill);
  color: var(--color-text-primary);

  @include type.text-inherit;
  @include type.text-align-start;

  cursor: pointer;
}

.card:hover, .card:focus-visible {
  background: var(--color-hover);
}

.info {
  display: grid;
  gap: var(--space-xs);
  min-inline-size: 0;
}

.label {
  color: var(--color-accent);

  @include type.text-style(compact);
  @include type.text-weight(semibold);
  @include type.text-uppercase;
}

.summary, .count, .arrow {
  color: var(--color-text-secondary);
}

.summary, .count {
  overflow: hidden;

  @include type.text-style(compact);

  text-overflow: ellipsis;
  white-space: nowrap;
}

@media (width > 46rem) {
  :global(:root[data-ambient-desktop]) .card {
    min-block-size: 96px;
    gap: 16px;
    background: var(--ag-mix-fill);
    padding: 15px;
  }

  :global(:root[data-ambient-desktop]) .card:hover,
  :global(:root[data-ambient-desktop]) .card:focus-visible {
    box-shadow: inset 0 0 0 1px var(--color-accent);
  }

  :global(:root[data-ambient-desktop]) .label,
  :global(:root[data-ambient-desktop]) .count {
    display: none;
  }

  :global(:root[data-ambient-desktop]) .info strong {
    @include type.text-style(lead);
    @include type.text-weight(bold);
  }

  :global(:root[data-ambient-desktop]) .summary {
    @include type.text-style(body);
  }
}
</style>
