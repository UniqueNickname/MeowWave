<script setup lang="ts">
import type { usePlaylists } from '../../../features/manage-playlists'
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { CatalogDestination, DiscoveryDestination, Playlist } from '../../../shared/platform'
import { Disc3, Heart, ListMusic, PanelLeftClose, PanelLeftOpen, Plus, Search, UserRound } from '@lucide/vue'
import { computed, nextTick, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { UiButton, UiField, UiMediaListItem } from '../../../shared/ui'
import LibraryAlbumList from './LibraryAlbumList.vue'
import LibraryArtistList from './LibraryArtistList.vue'

const props = defineProps<{ active: boolean; playlists: ReturnType<typeof usePlaylists>; libraryRevision: number; artistRevision: number; selectedArtistId?: string; selectedPlaylistId?: string; selectedAlbumId?: string; selectedLiked?: boolean; playlistArtwork?: (id: string) => string | null }>()
const emit = defineEmits<{ openPlaylist: [playlist: Playlist]; openLikedTracks: []; openSavedAlbums: []; openAlbum: [destination: CatalogDestination]; openArtist: [destination: CatalogDestination | DiscoveryDestination] }>()
const categories = [
  { id: 'playlists', title: 'libraryPlaylists', empty: 'libraryNoPlaylists', icon: ListMusic },
  { id: 'albums', title: 'libraryAlbums', empty: 'libraryNoAlbums', icon: Disc3 },
  { id: 'artists', title: 'libraryArtists', empty: 'libraryNoArtists', icon: UserRound },
] as const
type Category = typeof categories[number]['id']
const compact = defineModel<boolean>({ required: true })
const selected = ref<Category | 'all'>('all')
const content = ref<HTMLElement>()
const title = ref('')
const search = ref('')
const formOpen = ref(false)
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const { items, cursor, cached, load, loading, loadFailed, create, creating, createFailed } =
  props.playlists
const visiblePlaylists = computed(() => {
  const query = compact.value ? '' : search.value.trim().toLocaleLowerCase()
  return query ? items.value.filter(item => item.title.toLocaleLowerCase().includes(query)) : items.value
})

watch([search, compact, cursor, loading, loadFailed], ([query, collapsed, next, busy, failed]) => {
  if ((query.trim() || collapsed) && next && !busy && !failed) void load()
}, { immediate: true })

async function openCategory(category: Category) {
  selected.value = category
  compact.value = false
  await nextTick()
  const target = content.value?.querySelector<HTMLElement>(`#library-${  category}`)
  target?.focus()
}

async function showForm() {
  formOpen.value = true
  await nextTick()
  content.value?.querySelector<HTMLInputElement>('#playlist-title')?.focus()
}

async function submitPlaylist() {
  if (await create(title.value)) {
    title.value = ''
    formOpen.value = false
    await nextTick()
    content.value?.querySelector<HTMLElement>('#library-new-playlist')?.focus()
  }
}
</script>

<template>
  <aside id="media-library" :class="[$style.library, { [$style.compact]: compact }]" aria-labelledby="library-title">
    <header>
      <h2 id="library-title" :class="{ [$style['screen-reader']]: compact }">
        {{ t('library') }}
      </h2>
      <UiButton
        id="toggle-media-library" :class="$style['icon-button']" variant="ghost"
        :aria-expanded="!compact" aria-controls="library-content"
        :aria-label="t(compact ? 'libraryExpand' : 'libraryCollapse')"
        :title="t(compact ? 'libraryExpand' : 'libraryCollapse')"
        @click="compact = !compact"
      >
        <PanelLeftOpen v-if="compact" :size="19" aria-hidden="true" />
        <PanelLeftClose v-else :size="19" aria-hidden="true" />
      </UiButton>
    </header>
    <div id="library-content" ref="content" :class="{ [$style.rail]: compact }">
      <template v-if="!compact">
        <div :class="$style.filters" role="group" :aria-label="t('libraryCategories')">
          <UiButton variant="ghost" :aria-pressed="selected === 'all'" @click="selected = 'all'">
            {{ t('libraryAll') }}
          </UiButton>
          <UiButton
            v-for="category in categories" :key="category.id" variant="ghost"
            :aria-pressed="selected === category.id" @click="openCategory(category.id)"
          >
            {{ t(category.title) }}
          </UiButton>
        </div>
        <UiField
          v-if="active" id="library-search" v-model="search" type="search"
          :label="t('librarySearchItems')" :max-length="200" inline-label
        >
          <template #icon><Search :size="16" /></template>
        </UiField>
      </template>
      <UiMediaListItem
        v-if="active" id="library-liked-tracks" :title="t('libraryLikedTracks')" :active="selectedLiked" :compact="compact"
        @open="emit('openLikedTracks')"
      >
        <template #fallback>
          <Heart :class="$style.heart" :size="19" aria-hidden="true" />
        </template>
      </UiMediaListItem>
      <template v-for="category in categories" :key="category.id">
        <section v-if="compact || selected === 'all' || selected === category.id" :aria-label="t(category.title)">
          <h3 v-if="!compact" :id="`library-${ category.id}`" tabindex="-1">
            <component :is="category.icon" :size="17" aria-hidden="true" /> {{ t(category.title) }}
          </h3>
          <template v-if="category.id === 'playlists' && active">
            <UiButton v-if="!compact && !formOpen" id="library-new-playlist" :class="$style['small-button']" variant="ghost" @click="showForm">
              <Plus :size="16" aria-hidden="true" /> {{ t('playlistCreate') }}
            </UiButton>
            <form v-else-if="!compact && formOpen" id="library-create-playlist" @submit.prevent="submitPlaylist">
              <UiField
                id="playlist-title" v-model="title" :label="t('playlistName')"
                :max-length="200" :disabled="creating" required
              />
              <div :class="$style['form-actions']">
                <UiButton :class="$style['small-button']" type="submit" :disabled="creating || !title.trim()">
                  {{ t('playlistSave') }}
                </UiButton>
                <UiButton :class="$style['small-button']" variant="ghost" :disabled="creating" @click="formOpen = false">
                  {{ t('playlistCancel') }}
                </UiButton>
              </div>
              <p v-if="createFailed" role="alert" :class="$style.error">
                {{ t('playlistCreateError') }}
              </p>
            </form>
            <template v-if="cached && !compact">
              <p role="status">
                {{ t('playlistCached') }}
              </p>
              <UiButton id="library-reload-playlists" :class="$style['small-button']" variant="ghost" :disabled="loading" @click="load(true)">
                {{ t('playlistReload') }}
              </UiButton>
            </template>
            <ul v-if="visiblePlaylists.length">
              <li v-for="playlist in visiblePlaylists" :id="`playlist-${ playlist.id}`" :key="playlist.id">
                <UiMediaListItem
                  :title="playlist.title" :active="selectedPlaylistId === playlist.id" :compact="compact" :artwork="playlistArtwork?.(playlist.id)"
                  :subtitle="playlist.creation_status ? t(playlist.creation_status === 'pending' ? 'playlistCreationPending' : 'playlistCreationConflict') : t('playlistItemCount', { count: playlist.item_count })"
                  @open="emit('openPlaylist', playlist)"
                >
                  <template #fallback>
                    <ListMusic :size="18" />
                  </template>
                </UiMediaListItem>
              </li>
            </ul>
            <p v-else-if="!compact && !loading && !loadFailed">
              {{ t(search.trim() && items.length ? 'libraryNoMatchingPlaylists' : category.empty) }}
            </p>
            <p v-if="loading && !compact" role="status">
              {{ t('playlistLoading') }}
            </p>
            <p v-if="loadFailed && !compact" role="alert" :class="$style.error">
              {{ t('playlistLoadError') }}
            </p>
            <UiButton
              v-if="!compact && (cursor || loadFailed)" id="library-more-playlists" :class="$style['small-button']" variant="ghost"
              :disabled="loading" @click="load(loadFailed)"
            >
              {{ t(loadFailed ? 'authRetry' : 'catalogMore') }}
            </UiButton>
          </template>
          <LibraryAlbumList
            v-else-if="active && category.id === 'albums'" :query="search" :revision="libraryRevision" :selected-id="selectedAlbumId" :compact="compact"
            @open="emit('openAlbum', $event)" @open-all="emit('openSavedAlbums')"
          />
          <LibraryArtistList
            v-else-if="active && category.id === 'artists'" :query="search" :revision="libraryRevision + artistRevision" :selected-id="selectedArtistId" :compact="compact"
            @open="emit('openArtist', $event)"
          />
          <p v-else-if="!compact">
            {{ t(category.empty) }}
          </p>
        </section>
      </template>
    </div>
  </aside>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;
@use '../../../shared/styles/breakpoints' as screen;

.library {
  min-inline-size: 0;
  overflow: auto;
  padding: var(--space-sm);
  border: var(--border-width) solid var(--library-edge, var(--color-panel-border));
  border-radius: var(--radius-panel);
  background: var(--library-surface, var(--color-surface));
  background-image: var(--fill-panel);
  color: var(--library-ink, var(--color-text-primary));
  box-shadow: var(--panel-shadow);
}

.library :focus-visible {
  outline-color: var(--library-focus, var(--color-focus));
}

.library button {
  color: var(--library-ink, var(--color-accent));
}

:where(.library) header, :where(.library) h3 {
  display: flex;
  align-items: center;
  gap: var(--space-sm);
}

:where(.library) header {
  justify-content: space-between;
  padding-inline-start: var(--space-xs);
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

.icon-button {
  padding: 0;
  inline-size: 2.5rem;
  min-block-size: 2.5rem;
  flex: none;
}

.compact header {
  justify-content: center;
  padding: 0;
}

.rail {
  display: grid;
  justify-items: center;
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

.heart {
  fill: currentcolor;
  color: var(--color-accent);
}

.filters {
  display: flex;
  flex-wrap: wrap;
  gap: var(--space-xs);
  margin-block: var(--space-sm);
}

.filters button {
  padding: var(--space-xs) var(--space-sm);
  min-block-size: 2rem;

  @include type.text-style(compact);
}

.filters [aria-pressed='true'] {
  background: var(--library-selected, var(--color-selected));
}

:where(.library) section {
  padding: var(--space-sm) var(--space-xs);
  border-block-start: 1px solid var(--library-edge, var(--color-panel-border));
}

:where(.library) h3, :where(.library) p {
  margin: 0;

  @include type.text-style(secondary);
}

:where(.library) h3 svg {
  color: var(--library-ink, var(--color-accent));
}

:where(.library) p {
  margin-block-start: var(--space-xs);
  color: var(--library-muted, var(--color-text-secondary));
}

.small-button {
  min-block-size: 2rem;
  padding: var(--space-xs) var(--space-sm);

  @include type.text-style(secondary);
}

:where(.library) form {
  display: grid;
  gap: var(--space-sm);
  margin-block: var(--space-sm);
}

.form-actions {
  display: flex;
  flex-wrap: wrap;
  gap: var(--space-xs);
}

.error {
  color: var(--library-error, var(--color-error));
}

:where(.library) ul {
  margin: var(--space-xs) 0;
  padding: 0;
  list-style: none;
}

:where(.library) li {
  min-inline-size: 0;
  border-radius: var(--radius-control);
}

:where(.library) small {
  color: var(--library-muted, var(--color-text-secondary));
}

@include screen.screen-max(tablet) {
  .compact {
    display: flex;
    align-items: center;
    gap: var(--space-sm);
  }

  .rail, .rail ul {
    display: flex;
    flex-wrap: wrap;
    margin-block-start: 0;
  }
}
</style>
