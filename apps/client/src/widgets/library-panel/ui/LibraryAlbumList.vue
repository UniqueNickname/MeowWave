<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { CatalogDestination, DiscoveryDestination } from '../../../shared/platform'
import type { LibrarySort } from '../model/librarySort'
import { computed, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { CatalogMediaCard } from '../../../entities/catalog-entry'
import { UiButton, UiMediaGrid, UiSelect } from '../../../shared/ui'
import { compareDate } from '../model/librarySort'
import { useSavedAlbums } from '../model/useSavedAlbums'
import LibraryAlbumItem from './LibraryAlbumItem.vue'

const props = defineProps<{ revision: number; query: string; selectedId?: string; compact?: boolean; grid?: boolean }>()
defineEmits<{ open: [destination: CatalogDestination | DiscoveryDestination] }>()
const { t, locale } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const { items, loading, failed, hasMore, load } = useSavedAlbums(() => true, () => props.revision)
const sort = ref<LibrarySort>('title')
const sortOptions = computed<{ value: LibrarySort; label: string }[]>(() => [
  { value: 'title', label: t('librarySortName') },
  { value: 'artist', label: t('librarySortArtist') },
  { value: 'added', label: t('librarySortAdded') },
  { value: 'released', label: t('librarySortReleased') },
])
const visible = computed(() => {
  const query = props.compact ? '' : props.query.trim().toLocaleLowerCase()
  return items.value.filter(({ release }) => !query || [release.title, ...release.artists.map(artist => artist.name)].some(value => value.toLocaleLowerCase().includes(query)))
    .sort(({ release: a }, { release: b }) => {
      const by = sort.value === 'artist' ? (a.artists[0]?.name ?? '').localeCompare(b.artists[0]?.name ?? '', locale.value)
        : sort.value === 'added' ? compareDate(a.saved_at, b.saved_at)
          : sort.value === 'released' ? compareDate(a.release_date, b.release_date) : 0
      return by || a.title.localeCompare(b.title, locale.value) || a.id.localeCompare(b.id)
    })
})
watch([() => props.query, () => props.compact, () => props.grid, hasMore, loading, failed], ([query, compact, grid, more, busy, error]) => {
  if ((query.trim() || compact || grid || !items.value.length) && more && !busy && !error) void load()
}, { immediate: true })
</script>

<template>
  <div v-if="grid" :class="$style.sort">
    <label for="library-album-sort">{{ t('librarySort') }}</label>
    <UiSelect id="library-album-sort" v-model="sort" :label="t('librarySort')" :options="sortOptions" :class="$style['sort-control']" />
  </div>
  <UiMediaGrid v-if="grid && visible.length" :title="t('libraryAlbums')" :count="visible.length">
    <CatalogMediaCard v-for="item in visible" :key="item.release.id" :entry="item" @open="$emit('open', $event)" />
  </UiMediaGrid>
  <section v-else-if="visible.length" :aria-label="t('libraryAlbums')" :aria-busy="loading">
    <h3 v-if="!compact" id="library-albums">
      {{ t('libraryAlbums') }}
    </h3>
    <ul :class="[$style.albums, { [$style.compact]: compact }]">
      <li v-for="item in visible" :key="item.release.id">
        <LibraryAlbumItem :entry="item" :active="Boolean(selectedId && (selectedId === item.release.id || selectedId === item.release.discovery_id))" :compact="compact" @open="$emit('open', $event)" />
      </li>
    </ul>
  </section>
  <p v-if="grid && !loading && !failed && !visible.length">
    {{ t('libraryNoItems') }}
  </p>
  <UiButton v-if="(hasMore || failed) && !compact" variant="ghost" :disabled="loading" @click="load(failed)">
    {{ t(failed ? 'authRetry' : 'catalogMore') }}
  </UiButton>
</template>

<style module lang="scss">
.sort {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--space-sm);
  margin-block-start: var(--space-md);
  color: var(--color-text-secondary);
}

.sort-control {
  inline-size: min(100%, 15rem);
}

.albums {
  margin: 0;
  padding: 0;
  list-style: none;
}

.compact {
  display: grid;
  justify-items: center;
  gap: var(--space-xs);
}
</style>
