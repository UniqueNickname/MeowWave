<script setup lang="ts">
import type { usePlaylists } from '../../../features/manage-playlists'
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { CatalogDestination, DiscoveryDestination, Playlist } from '../../../shared/platform'
import { Heart, ListMusic, PanelLeftClose, PanelLeftOpen, Search, X } from '@lucide/vue'
import { computed, nextTick, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { UiButton, UiField, UiIconButton, UiMediaListItem } from '../../../shared/ui'
import LibraryAlbumList from './LibraryAlbumList.vue'
import LibraryArtistList from './LibraryArtistList.vue'

const props = defineProps<{ active: boolean; playlists: ReturnType<typeof usePlaylists>; libraryRevision: number; artistRevision: number; albumRevision: number; selectedArtistId?: string; selectedPlaylistId?: string; selectedAlbumId?: string; selectedLiked?: boolean; playlistArtwork?: (id: string) => string | null }>()
const emit = defineEmits<{ openPlaylist: [playlist: Playlist]; openLikedTracks: []; openAlbum: [destination: CatalogDestination | DiscoveryDestination]; openArtist: [destination: CatalogDestination | DiscoveryDestination] }>()
const categories = [
  { id: 'playlists', title: 'libraryPlaylists' },
  { id: 'albums', title: 'libraryAlbums' },
  { id: 'artists', title: 'libraryArtists' },
] as const
type Category = typeof categories[number]['id']
const compact = defineModel<boolean>({ required: true })
const selected = ref<Category | 'all'>('all')
const search = ref('')
const searchOpen = ref(false)
const searchField = ref<InstanceType<typeof UiField>>()
const searchButton = ref<InstanceType<typeof UiIconButton>>()
async function toggleSearch() {
  searchOpen.value = !searchOpen.value
  if (!searchOpen.value) search.value = ''
  await nextTick()
  if (searchOpen.value) searchField.value?.focus()
  else searchButton.value?.$el.focus()
}
watch(compact, (collapsed) => {
  if (collapsed) {
    searchOpen.value = false
    search.value = ''
  }
})
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const { items, cursor, load, loading, loadFailed } =
  props.playlists
const visiblePlaylists = computed(() => {
  const query = compact.value ? '' : search.value.trim().toLocaleLowerCase()
  return query ? items.value.filter(item => item.title.toLocaleLowerCase().includes(query)) : items.value
})

watch([search, compact, cursor, loading, loadFailed], ([query, collapsed, next, busy, failed]) => {
  if ((query.trim() || collapsed || !items.value.length) && next && !busy && !failed) void load()
}, { immediate: true })
</script>

<template>
  <aside id="media-library" :class="[$style.library, { [$style.compact]: compact }]" aria-labelledby="library-title">
    <header>
      <h2 id="library-title" :class="{ [$style['screen-reader']]: compact }">
        {{ t('library') }}
      </h2>
      <div :class="$style['header-actions']">
        <UiIconButton
          v-if="!compact && active" id="toggle-library-search" ref="searchButton" compact
          :label="t(searchOpen ? 'close' : 'librarySearchItems')" :pressed="searchOpen"
          :aria-expanded="searchOpen" aria-controls="library-search" @click="toggleSearch"
        >
          <X v-if="searchOpen" :size="18" aria-hidden="true" />
          <Search v-else :size="18" aria-hidden="true" />
        </UiIconButton>
        <UiIconButton
          id="toggle-media-library" compact :aria-expanded="!compact" aria-controls="library-content"
          :label="t(compact ? 'libraryExpand' : 'libraryCollapse')"
          @click="compact = !compact"
        >
          <PanelLeftOpen v-if="compact" :size="18" aria-hidden="true" />
          <PanelLeftClose v-else :size="18" aria-hidden="true" />
        </UiIconButton>
      </div>
    </header>
    <div v-if="!compact" :class="$style.controls">
      <div :class="$style.filters" role="group" :aria-label="t('libraryCategories')">
        <UiButton variant="soft" :aria-pressed="selected === 'all'" @click="selected = 'all'">
          {{ t('libraryAll') }}
        </UiButton>
        <UiButton
          v-for="category in categories" :key="category.id" variant="soft"
          :aria-pressed="selected === category.id" @click="selected = category.id"
        >
          {{ t(category.title) }}
        </UiButton>
      </div>
      <Transition :name="$style['search-reveal']">
        <UiField
          v-if="active && searchOpen" id="library-search" ref="searchField" v-model="search" type="search"
          :label="t('librarySearchItems')" :max-length="200" inline-label
          :class="$style['search-field']" @keydown.esc.stop.prevent="toggleSearch"
        >
          <template #icon>
            <Search :size="16" />
          </template>
        </UiField>
      </Transition>
    </div>
    <div id="library-content" :class="[$style.content, { [$style.rail]: compact }]">
      <UiMediaListItem
        v-if="active" id="library-liked-tracks" :title="t('libraryLikedTracks')" :subtitle="t('collectionPlaylist')" :active="selectedLiked" :compact="compact" fallback-gradient fallback-tone="favorite"
        @open="emit('openLikedTracks')"
      >
        <template #fallback>
          <Heart :size="19" fill="currentColor" aria-hidden="true" />
        </template>
      </UiMediaListItem>
      <template v-if="active">
        <template v-if="compact || selected === 'all' || selected === 'playlists'">
          <section v-if="visiblePlaylists.length" :aria-label="t('libraryPlaylists')">
            <h3 v-if="!compact" id="library-playlists">
              {{ t('libraryPlaylists') }}
            </h3>
            <ul>
              <li v-for="playlist in visiblePlaylists" :id="`playlist-${ playlist.id}`" :key="playlist.id">
                <UiMediaListItem
                  :title="playlist.title" :active="selectedPlaylistId === playlist.id" :compact="compact" :artwork="playlistArtwork?.(playlist.id)"
                  :subtitle="playlist.creation_status ? t(playlist.creation_status === 'pending' ? 'playlistCreationPending' : 'playlistCreationConflict') : t('libraryPlaylistSubtitle', { count: playlist.item_count }, playlist.item_count)"
                  @open="emit('openPlaylist', playlist)"
                >
                  <template #fallback>
                    <ListMusic :size="18" />
                  </template>
                </UiMediaListItem>
              </li>
            </ul>
          </section>
          <UiButton
            v-if="!compact && (cursor || loadFailed)" id="library-more-playlists" :class="$style['small-button']" variant="ghost"
            :disabled="loading" @click="load(loadFailed)"
          >
            {{ t(loadFailed ? 'authRetry' : 'catalogMore') }}
          </UiButton>
        </template>
        <LibraryAlbumList
          v-if="compact || selected === 'all' || selected === 'albums'" :query="search" :revision="libraryRevision + albumRevision" :selected-id="selectedAlbumId" :compact="compact"
          @open="emit('openAlbum', $event)"
        />
        <LibraryArtistList
          v-if="compact || selected === 'all' || selected === 'artists'" :query="search" :revision="libraryRevision + artistRevision" :selected-id="selectedArtistId" :compact="compact"
          @open="emit('openArtist', $event)"
        />
      </template>
    </div>
  </aside>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;
@use '../../../shared/styles/breakpoints' as screen;

.library {
  position: relative;
  min-inline-size: 0;
  display: flex;
  flex-direction: column;
  min-block-size: 0;
  overflow: hidden;
  padding: var(--space-sm);
  border: var(--panel-border-width) solid var(--glass-border, var(--color-panel-border));
  border-radius: var(--workspace-panel-radius, var(--radius-panel));
  background: var(--workspace-surface, var(--color-surface));
  background-image: var(--ag-rail-fill, var(--fill-panel));
  color: var(--color-text-primary);
  box-shadow: var(--panel-shadow);
}

.library header, .controls {
  flex: none;
}

.content {
  // Screen-reader section headings must scroll with the library, not the window.
  position: relative;
  overscroll-behavior-y: contain;
  flex: 1;
  min-block-size: 0;
  min-inline-size: 0;
  overflow: auto;
}

.library :focus-visible {
  outline-color: var(--color-focus);
}

:where(.library) header, :where(.library) h3 {
  display: flex;
  align-items: center;
  gap: var(--space-sm);
}

:where(.library) header {
  justify-content: space-between;
  padding: var(--space-sm) var(--space-xs) 0 var(--space-sm);
}

:where(.library) h2 {
  @include type.text-style(body);

  margin: 0;
}

.screen-reader {
  position: absolute;
  inline-size: 1px;
  block-size: 1px;
  overflow: hidden;
  clip-path: inset(50%);
}

.header-actions {
  display: flex;
  flex: none;
  align-items: center;
  gap: var(--space-xs);
}

.search-field {
  margin: 0 var(--space-sm) var(--space-sm);
}

.search-reveal-enter-active, .search-reveal-leave-active {
  transition: opacity var(--motion-duration-fast) var(--motion-ease), transform var(--motion-duration-fast) var(--motion-ease);
}

.search-reveal-enter-from, .search-reveal-leave-to {
  opacity: 0;
  transform: translateY(-4px);
}

@media (prefers-reduced-motion: reduce) {
  .search-reveal-enter-active, .search-reveal-leave-active {
    transition: none;
  }
}

.library.compact {
  padding: var(--space-xs);
}

.compact header {
  justify-content: center;
  padding: 0;
}

.rail {
  display: grid;
  align-content: start;
  place-items: start center;
  gap: var(--space-xs);
  margin-block-start: var(--space-sm);
}

.rail section {
  padding: 0;
  border: 0;
}

.rail ul {
  display: grid;
  justify-items: center;
  gap: var(--space-xs);
  margin: 0;
}

.filters {
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  gap: var(--space-xs);
  margin: var(--space-sm);
}

.filters button {
  min-inline-size: 0;
  padding: var(--space-xs);
  min-block-size: var(--control-size-compact);
  border-radius: var(--radius-pill);
  background: color-mix(in srgb, var(--color-elevated) 64%, transparent);
  border-color: var(--glass-border);
  color: var(--color-text-secondary);

  @include type.text-style(compact);
  @include type.text-weight(medium);
}

.filters [aria-pressed='true'] {
  background: var(--color-accent);
  border-color: transparent;
  color: var(--color-on-accent);
}

:where(.library) section {
  padding: 0;
  border: 0;
}

:where(.library) h3 {
  position: absolute;
  inline-size: 1px;
  block-size: 1px;
  overflow: hidden;
  clip-path: inset(50%);
}

:where(.library) p {
  margin: 0;

  @include type.text-style(secondary);
}

:where(.library) p {
  margin-block-start: var(--space-xs);
  color: var(--color-text-secondary);
}

.small-button {
  min-block-size: 2rem;
  padding: var(--space-xs) var(--space-sm);

  @include type.text-style(secondary);
}

:where(.library) ul {
  margin: 0;
  padding: 0;
  list-style: none;
}

:where(.library) li {
  min-inline-size: 0;
  border-radius: var(--radius-control);
}

:where(.library) small {
  color: var(--color-text-secondary);
}

@include screen.screen-max(tablet) {
  .library:not(.compact) .content {
    max-block-size: 24rem;
  }

  .compact {
    display: flex;
    flex-direction: row;
    align-items: center;
    gap: var(--space-sm);
  }

  .rail, .rail ul {
    display: flex;
    flex-wrap: wrap;
    margin-block-start: 0;
  }
}

@media (width > 46rem) {
  :global(:root[data-ambient-desktop]) .library {
    border-radius: 30px;
    background-color: transparent;
    padding: 14px 9px 10px;
  }

  :global(:root[data-ambient-desktop]) .library:not(.compact) header {
    min-block-size: 42px;
    padding: 0 9px 0 10px;
  }

  :global(:root[data-ambient-desktop]) .library h2 {
    @include type.text-style(lead);
    @include type.text-weight(bold);
  }

  :global(:root[data-ambient-desktop]) .filters {
    margin: 13px 8px 16px;
    gap: 7px 8px;
  }

  :global(:root[data-ambient-desktop]) .filters button {
    min-block-size: 33px;
  }

  :global(:root[data-ambient-desktop]) .content:not(.rail) ul {
    display: grid;
    gap: 1px;
  }

  :global(:root[data-ambient-desktop]) .content:not(.rail) {
    display: flex;
    flex-direction: column;
    gap: 1px;
  }

  :global(:root[data-ambient-desktop]) .content:not(.rail) > * {
    flex: none;
  }

  :global(:root[data-ambient-desktop]) .library.compact {
    padding: 14px 9px;
  }

  :global(:root[data-ambient-desktop]) .rail {
    gap: 14px;
  }

  :global(:root[data-ambient-desktop]) .rail ul {
    gap: 14px;
  }
}
</style>
