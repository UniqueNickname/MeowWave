<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { CatalogTrack } from '../../../shared/platform'
import type { RecommendationCollection } from '../../../shared/platform/recommendations'
import { ChevronRight, Music2 } from '@lucide/vue'
import { computed, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { readCatalogArtwork } from '../../../shared/platform/catalog'
import { readDiscoveryArtwork } from '../../../shared/platform/discovery'
import { mixArtists, mixArtworkTracks, mixCounts } from '../model/dailyMixSummary'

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
  const day = new Date(`${props.collection.slot}T00:00:00Z`)
  return Number.isNaN(day.getTime()) ? t('recommendationDailyMix') : t('recommendationMixDay', {
    day: day.toLocaleDateString(locale.value, { weekday: 'long', timeZone: 'UTC' }),
  })
})
const tiles = computed(() => mixArtworkTracks(props.tracks))
const tileIdentity = computed(() => JSON.stringify(tiles.value.map(track => [track.id, track.metadata?.artwork_url])))
const artwork = ref<(string | null)[]>([])
watch(tileIdentity, (_, __, onCleanup) => {
  artwork.value = []
  let active = true
  onCleanup(() => { active = false })
  void Promise.all(tiles.value.map(async (track) => {
    const local = await readCatalogArtwork('recording', track.id).catch(() => null)
    const url = track.metadata?.artwork_url
    return local ?? (url ? await readDiscoveryArtwork(url).catch(() => null) : null)
  })).then((images) => {
    if (active) artwork.value = images
  })
}, { immediate: true })
</script>

<template>
  <button type="button" :class="$style.card" @click="$emit('open')">
    <span :class="$style.collage" aria-hidden="true">
      <span v-for="index in 4" :key="index" :class="$style.tile">
        <img v-if="artwork[index - 1]" :src="artwork[index - 1] ?? undefined" alt="">
        <Music2 v-else :size="18" />
      </span>
    </span>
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
.card {
  display: grid;
  grid-template-columns: auto minmax(0, 1fr) auto;
  align-items: center;
  gap: var(--space-sm);
  inline-size: 100%;
  padding: var(--space-sm);
  border: 1px solid var(--color-panel-border);
  border-radius: var(--radius-panel);
  background: var(--color-elevated);
  color: var(--color-text-primary);
  font: inherit;
  text-align: start;
  cursor: pointer;
}

.card:hover, .card:focus-visible {
  background: var(--color-hover);
}

.collage {
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  grid-template-rows: repeat(2, minmax(0, 1fr));
  inline-size: 5rem;
  aspect-ratio: 1;
  overflow: hidden;
  border-radius: var(--radius-control);
}

.tile {
  display: grid;
  place-items: center;
  overflow: hidden;
  background: var(--color-field);
  color: var(--color-text-muted);
}

.tile img {
  inline-size: 100%;
  block-size: 100%;
  object-fit: cover;
}

.info {
  display: grid;
  gap: var(--space-xs);
  min-inline-size: 0;
}

.label {
  color: var(--color-accent);
  font-size: 0.75rem;
  font-weight: 650;
  text-transform: uppercase;
}

.summary, .count, .arrow {
  color: var(--color-text-secondary);
}

.summary, .count {
  overflow: hidden;
  font-size: 0.8125rem;
  text-overflow: ellipsis;
  white-space: nowrap;
}
</style>
