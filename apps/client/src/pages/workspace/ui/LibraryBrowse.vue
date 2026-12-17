<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { CatalogDestination, DiscoveryDestination } from '../../../shared/platform'
import type { LibrarySection } from '../model/section'
import { Disc3, Heart, ListMusic, Search, UserRound } from '@lucide/vue'
import { ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { UiAlbumCard, UiButton, UiField, UiMediaGrid } from '../../../shared/ui'
import { LibraryAlbumList, LibraryArtistList } from '../../../widgets/library-panel'

defineProps<{ section: LibrarySection; albumRevision: number; artistRevision: number }>()
defineEmits<{ navigate: [section: LibrarySection]; open: [destination: CatalogDestination | DiscoveryDestination]; liked: [] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const query = ref('')
const searchField = ref<InstanceType<typeof UiField>>()
const sections = [
  { id: 'library', label: 'libraryAll' },
  { id: 'library-playlists', label: 'libraryPlaylists' },
  { id: 'library-albums', label: 'libraryAlbums' },
  { id: 'library-artists', label: 'libraryArtists' },
] as const
</script>

<template>
  <div :class="$style.page">
    <UiMediaGrid v-if="section === 'library'" :title="t('libraryCategories')" :count="4">
      <UiAlbumCard id="library-playlists-card" :title="t('libraryPlaylists')" fallback-gradient @open="$emit('navigate', 'library-playlists')">
        <template #fallback>
          <ListMusic :size="36" />
        </template>
      </UiAlbumCard>
      <UiAlbumCard id="library-albums-card" :title="t('libraryAlbums')" fallback-gradient @open="$emit('navigate', 'library-albums')">
        <template #fallback>
          <Disc3 :size="36" />
        </template>
      </UiAlbumCard>
      <UiAlbumCard id="library-artists-card" :title="t('libraryArtists')" fallback-gradient @open="$emit('navigate', 'library-artists')">
        <template #fallback>
          <UserRound :size="36" />
        </template>
      </UiAlbumCard>
      <UiAlbumCard :title="t('libraryLikedTracks')" fallback-gradient @open="$emit('liked')">
        <template #fallback>
          <Heart :size="36" />
        </template>
      </UiAlbumCard>
    </UiMediaGrid>
    <nav v-else :class="$style.filters" :aria-label="t('libraryCategories')">
      <UiButton v-for="item in sections" :key="item.id" variant="ghost" :aria-current="section === item.id ? 'page' : undefined" @click="$emit('navigate', item.id)">
        {{ t(item.label) }}
      </UiButton>
      <UiButton variant="ghost" @click="$emit('liked')">
        {{ t('libraryLikedTracks') }}
      </UiButton>
    </nav>
    <form v-if="section !== 'library'" role="search" @submit.prevent="searchField?.focus()">
      <UiField
        id="library-page-search" ref="searchField" v-model="query" type="search"
        :label="t('librarySearchItems')" :max-length="200" autocomplete="off" inline-label :icon-submit-label="t('catalogSubmit')"
      >
        <template #icon>
          <Search :size="18" aria-hidden="true" />
        </template>
      </UiField>
    </form>
    <slot v-if="section === 'library-playlists'" :query="query" />
    <LibraryAlbumList v-if="section === 'library-albums'" :revision="albumRevision" :query="query" grid @open="$emit('open', $event)" />
    <LibraryArtistList v-if="section === 'library-artists'" :revision="artistRevision" :query="query" grid @open="$emit('open', $event)" />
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
