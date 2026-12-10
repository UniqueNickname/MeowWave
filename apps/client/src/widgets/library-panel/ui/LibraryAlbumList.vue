<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { CatalogDestination } from '../../../shared/platform'
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { UiButton, UiSkeleton } from '../../../shared/ui'
import { useSavedAlbums } from '../model/useSavedAlbums'
import LibraryAlbumItem from './LibraryAlbumItem.vue'

const props = defineProps<{ revision: number; query: string; selectedId?: string }>()
defineEmits<{ open: [destination: CatalogDestination]; openAll: [] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const { items, loading, failed, hasMore, load } = useSavedAlbums(() => true, () => props.revision)
const visible = computed(() => {
  const query = props.query.trim().toLocaleLowerCase()
  return items.value.filter(({ release }) => !query || [release.title, ...release.artists.map(artist => artist.name)].some(value => value.toLocaleLowerCase().includes(query)))
})
</script>

<template>
  <div :aria-busy="loading">
    <ul v-if="visible.length" :class="$style.albums">
      <li v-for="item in visible" :key="item.release.id">
        <LibraryAlbumItem :entry="item" :active="selectedId === item.release.id" @open="$emit('open', $event)" />
      </li>
    </ul>
    <UiSkeleton v-if="loading && !items.length" />
    <p v-else-if="failed" role="status">
      {{ t('catalogUnavailable') }}
    </p>
    <p v-else-if="!visible.length && !loading">
      {{ t(query.trim() && items.length ? 'libraryNoMatchingAlbums' : 'libraryNoAlbums') }}
    </p>
    <UiButton v-if="hasMore || failed" variant="ghost" :disabled="loading" @click="load(failed)">
      {{ t(failed ? 'authRetry' : 'catalogMore') }}
    </UiButton>
    <UiButton v-if="items.length" variant="ghost" :class="$style.all" @click="$emit('openAll')">
      {{ t('libraryAlbums') }}
    </UiButton>
  </div>
</template>

<style module lang="scss">
.albums {
  margin: 0;
  padding: 0;
  list-style: none;
}

.all {
  min-block-size: var(--control-size-compact);
  padding: var(--space-xs);
  font-size: 0.75rem;
}
</style>
