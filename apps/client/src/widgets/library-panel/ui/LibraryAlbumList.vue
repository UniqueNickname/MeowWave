<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { CatalogDestination, DiscoveryDestination } from '../../../shared/platform'
import { Disc3 } from '@lucide/vue'
import { computed, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { CatalogMediaCard } from '../../../entities/catalog-entry'
import { UiButton, UiMediaGrid } from '../../../shared/ui'
import { useSavedAlbums } from '../model/useSavedAlbums'
import LibraryAlbumItem from './LibraryAlbumItem.vue'

const props = defineProps<{ revision: number; query: string; selectedId?: string; compact?: boolean; grid?: boolean }>()
defineEmits<{ open: [destination: CatalogDestination | DiscoveryDestination]; openAll: [] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const { items, loading, failed, hasMore, load } = useSavedAlbums(() => true, () => props.revision)
const visible = computed(() => {
  const query = props.compact ? '' : props.query.trim().toLocaleLowerCase()
  return items.value.filter(({ release }) => !query || [release.title, ...release.artists.map(artist => artist.name)].some(value => value.toLocaleLowerCase().includes(query)))
})
watch([() => props.query, () => props.compact, hasMore, loading, failed], ([query, compact, more, busy, error]) => {
  if ((query.trim() || compact || !items.value.length) && more && !busy && !error) void load()
}, { immediate: true })
</script>

<template>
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
  font-size: 0.75rem;
}
</style>
