<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { DiscographyFilter, DiscographyOrder } from '../model/discographyView'
import { Search } from '@lucide/vue'
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { UiButton, UiField, UiSelect } from '../../../shared/ui'

defineProps<{ filters: DiscographyFilter[] }>()
const filter = defineModel<DiscographyFilter>('filter', { required: true })
const query = defineModel<string>('query', { required: true })
const order = defineModel<DiscographyOrder>('order', { required: true })
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const sorts = computed(() => [
  { value: 'newest' as const, label: t('discographyNewest') },
  { value: 'oldest' as const, label: t('discographyOldest') },
])
</script>

<template>
  <div :class="$style.toolbar">
    <div :class="$style.filters" role="group" :aria-label="t('discographyFilter')">
      <UiButton
        v-for="item in filters" :key="item" :data-discography-filter="item"
        :variant="filter === item ? 'primary' : 'soft'" :aria-pressed="filter === item"
        @click="filter = item"
      >
        {{ t(item === 'all' ? 'catalogAll' : item) }}
      </UiButton>
    </div>
    <div :class="$style.search">
      <UiField id="discography-search" v-model="query" type="search" :label="t('discographySearch')" inline-label>
        <template #icon>
          <Search :size="16" />
        </template>
      </UiField>
      <UiSelect id="discography-sort" v-model="order" :label="t('discographySort')" :options="sorts" />
    </div>
  </div>
</template>

<style module lang="scss">
.toolbar {
  display: flex;
  flex-wrap: wrap;
  justify-content: space-between;
  align-items: center;
  gap: var(--space-sm) var(--space-md);
  margin-block-end: var(--space-sm);
}

.filters, .search {
  display: flex;
  flex-wrap: wrap;
  gap: var(--space-xs);
  min-inline-size: 0;
}

.search {
  flex: 0 1 24rem;
  justify-content: end;
}

.search > * {
  flex: 1 1 10rem;
  min-inline-size: 0;
}

.search > :last-child {
  flex: 0 1 10rem;
}

.filters button {
  border-radius: var(--radius-pill);
  min-block-size: var(--control-size-compact);
}

@container (width >= 62rem) {
  .toolbar {
    min-block-size: var(--control-size);
    margin-inline-start: 18rem;
  }
}
</style>
