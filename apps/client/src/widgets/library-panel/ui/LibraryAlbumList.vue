<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { CatalogDestination, DiscoveryDestination } from '../../../shared/platform'
import type { LibrarySort } from '../model/librarySort'
import { Disc3 } from '@lucide/vue'
import { computed, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { CatalogMediaCard } from '../../../entities/catalog-entry'
import { UiButton, UiMediaGrid } from '../../../shared/ui'
import { compareDate } from '../model/librarySort'
import { useSavedAlbums } from '../model/useSavedAlbums'
import LibraryAlbumItem from './LibraryAlbumItem.vue'

const props = defineProps<{ revision: number; query: string; selectedId?: string; compact?: boolean; grid?: boolean }>()
defineEmits<{ open: [destination: CatalogDestination | DiscoveryDestination]; openAll: [] }>()
const { t, locale } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const { items, loading, failed, hasMore, load } = useSavedAlbums(() => true, () => props.revision)
const sort = ref<LibrarySort>('title')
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
  <label v-if="grid" :class="$style.sort">
    {{ t('librarySort') }}
    <select v-model="sort">
      <option value="title">{{ t('librarySortName') }}</option>
      <option value="artist">{{ t('librarySortArtist') }}</option>
      <option value="added">{{ t('librarySortAdded') }}</option>
      <option value="released">{{ t('librarySortReleased') }}</option>
    </select>
  </label>
  <UiMediaGrid v-if="grid && visible.length" :title="t('libraryAlbums')" :count="visible.length">
    <CatalogMediaCard v-for="item in visible" :key="item.release.id" :entry="item" @open="$emit('open', $event)" />
  </UiMediaGrid>
  <section v-else-if="visible.length" :aria-label="t('libraryAlbums')" :aria-busy="loading">
    <h3 v-if="!compact" id="library-albums">
      <Disc3 :size="17" aria-hidden="true" /> {{ t('libraryAlbums') }}
    </h3>
    <ul :class="[$style.albums, { [$style.compact]: compact }]">
      <li v-for="item in visible" :key="item.release.id">
        <LibraryAlbumItem :entry="item" :active="Boolean(selectedId && (selectedId === item.release.id || selectedId === item.release.discovery_id))" :compact="compact" @open="$emit('open', $event)" />
      </li>
    </ul>
    <UiButton v-if="!compact && !query.trim()" variant="ghost" :class="$style.all" @click="$emit('openAll')">
      {{ t('libraryAlbums') }}
    </UiButton>
  </section>
  <p v-if="grid && !loading && !failed && !visible.length">{{ t('libraryNoItems') }}</p>
  <UiButton v-if="(hasMore || failed) && !compact" variant="ghost" :disabled="loading" @click="load(failed)">
    {{ t(failed ? 'authRetry' : 'catalogMore') }}
  </UiButton>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.sort {
  display: flex;
  align-items: center;
  gap: var(--space-sm);
  margin-block-start: var(--space-md);
  color: var(--color-text-secondary);
}

.sort select {
  padding: var(--space-xs);
  border: var(--border-width) solid var(--color-border);
  border-radius: var(--radius-control);
  background: var(--color-field);
  color: var(--color-text-primary);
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

.all {
  min-block-size: var(--control-size-compact);
  padding: var(--space-xs);

  @include type.text-style(compact);
}
</style>
