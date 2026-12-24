<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { CatalogFilter } from '../../../shared/platform'
import { useI18n } from 'vue-i18n'
import { UiMediaSliderSkeleton, UiTrackListSkeleton } from '../../../shared/ui'

defineProps<{ filter?: CatalogFilter }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
</script>

<template>
  <section :data-catalog-search-skeleton="filter ?? 'all'" :class="$style.section">
    <UiMediaSliderSkeleton v-if="!filter || filter === 'artist'" :title="t('catalogArtists')" size="artist" />
    <UiMediaSliderSkeleton v-if="!filter || filter === 'release'" :title="t('catalogReleases')" />
    <template v-if="!filter || filter === 'recording'">
      <h2>{{ t('catalogRecordings') }}</h2>
      <UiTrackListSkeleton />
    </template>
  </section>
</template>

<style module lang="scss">
.section {
  display: grid;
  gap: var(--space-sm);
  margin-block: var(--space-md);
  min-inline-size: 0;
}
</style>
