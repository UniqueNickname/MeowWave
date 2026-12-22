<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { DiscographyFilter, DiscographyOrder } from '../model/discographyView'
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { UiButton, UiExpandableSearch, UiSelect } from '../../../shared/ui'

defineProps<{ filters: DiscographyFilter[] }>()
const filter = defineModel<DiscographyFilter>('filter', { required: true })
const query = defineModel<string>('query', { required: true })
const order = defineModel<DiscographyOrder>('order', { required: true })
const expanded = defineModel<boolean>('expanded', { required: true })
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const sorts = computed(() => [
  { value: 'newest' as const, label: t('discographyNewest') },
  { value: 'oldest' as const, label: t('discographyOldest') },
])
</script>

<template>
  <div :class="$style.toolbar" data-discography-toolbar>
    <div :inert="expanded" :class="[$style.filters, { [$style.hidden]: expanded }]" role="group" :aria-label="t('discographyFilter')">
      <UiButton
        v-for="item in filters" :key="item" :data-discography-filter="item"
        :variant="filter === item ? 'primary' : 'soft'" :aria-pressed="filter === item"
        @click="filter = item"
      >
        {{ t(item === 'all' ? 'catalogAll' : item) }}
      </UiButton>
    </div>
    <UiExpandableSearch id="discography-search" v-model="query" v-model:expanded="expanded" :label="t('discographySearch')" :submit-label="t('discographySearch')" :close-label="t('close')" />
    <UiSelect id="discography-sort" v-model="order" :inert="expanded" :class="[$style.sort, { [$style.hidden]: expanded }]" :label="t('discographySort')" :options="sorts" variant="pill" />
  </div>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.toolbar {
  display: flex;
  flex-wrap: wrap;
  justify-content: flex-end;
  align-items: center;
  gap: var(--space-xs);
  min-inline-size: 0;
}

.hidden {
  visibility: hidden;
}

.filters {
  display: flex;
  flex-wrap: wrap;
  gap: var(--space-xs);
  min-inline-size: 0;
  max-inline-size: 100%;
}

.filters button {
  flex: none;
  border-radius: var(--radius-pill);
  min-block-size: var(--control-size-compact);
  padding: var(--space-xs) var(--space-sm);
  white-space: nowrap;

  @include type.text-style(secondary);
}

@media (width > 46rem) {
  :global(:root[data-ambient-desktop]) .toolbar,
  :global(:root[data-ambient-desktop]) .filters {
    gap: 10px;
  }

  :global(:root[data-ambient-desktop]) .filters button {
    min-block-size: 42px;
    padding-inline: 16px;

    @include type.text-style(action);
  }

  :global(:root[data-ambient-desktop]) .toolbar {
    --expandable-search-size: 42px;
  }

  :global(:root[data-ambient-desktop]) .sort {
    inline-size: 198px;
  }

  :global(:root[data-ambient-desktop]) .sort button {
    min-block-size: 42px;
    padding-inline: 16px;

    @include type.text-style(action);
  }
}
</style>
