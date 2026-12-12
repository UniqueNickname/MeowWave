<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { CatalogDestination, DiscoveryDestination } from '../../../shared/platform'
import type { LibrarySection } from '../model/section'
import { ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { UiButton, UiField } from '../../../shared/ui'
import { LibraryAlbumList, LibraryArtistList } from '../../../widgets/library-panel'

defineProps<{ section: LibrarySection; albumRevision: number; artistRevision: number }>()
defineEmits<{ navigate: [section: LibrarySection]; open: [destination: CatalogDestination | DiscoveryDestination]; liked: [] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const query = ref('')
const sections = [
  { id: 'library', label: 'libraryAll' },
  { id: 'library-playlists', label: 'libraryPlaylists' },
  { id: 'library-albums', label: 'libraryAlbums' },
  { id: 'library-artists', label: 'libraryArtists' },
] as const
</script>

<template>
  <div :class="$style.page">
    <nav :class="$style.filters" :aria-label="t('libraryCategories')">
      <UiButton v-for="item in sections" :key="item.id" variant="ghost" :aria-current="section === item.id ? 'page' : undefined" @click="$emit('navigate', item.id)">
        {{ t(item.label) }}
      </UiButton>
      <UiButton variant="ghost" @click="$emit('liked')">{{ t('libraryLikedTracks') }}</UiButton>
    </nav>
    <UiField id="library-page-search" v-model="query" type="search" :label="t('librarySearchItems')" :max-length="200" inline-label />
    <slot v-if="section === 'library' || section === 'library-playlists'" :query="query" />
    <LibraryAlbumList v-if="section === 'library' || section === 'library-albums'" :revision="albumRevision" :query="query" grid @open="$emit('open', $event)" />
    <LibraryArtistList v-if="section === 'library' || section === 'library-artists'" :revision="artistRevision" :query="query" grid @open="$emit('open', $event)" />
  </div>
</template>

<style module lang="scss">
.page {
  min-inline-size: 0;
  padding: var(--space-md);
}

.filters {
  display: flex;
  flex-wrap: wrap;
  gap: var(--space-xs);
  margin-block-end: var(--space-sm);
}

.filters [aria-current='page'] {
  background: var(--color-selected);
}
</style>
