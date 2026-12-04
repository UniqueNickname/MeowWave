<script setup lang="ts">
import { Disc3, ListMusic, PanelLeftClose, PanelLeftOpen, Plus } from '@lucide/vue'
import { nextTick, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import type { usePlaylists } from '../../../features/manage-playlists'
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { Playlist } from '../../../shared/platform'
import { UiButton, UiField } from '../../../shared/ui'

const categories = [
  { id: 'playlists', title: 'libraryPlaylists', empty: 'libraryNoPlaylists', icon: ListMusic },
  { id: 'albums', title: 'libraryAlbums', empty: 'libraryNoAlbums', icon: Disc3 },
] as const
type Category = typeof categories[number]['id']
const compact = defineModel<boolean>({ required: true })
const props = defineProps<{ active: boolean; playlists: ReturnType<typeof usePlaylists> }>()
const emit = defineEmits<{ openPlaylist: [playlist: Playlist] }>()
const selected = ref<Category | 'all'>('all')
const content = ref<HTMLElement>()
const title = ref('')
const formOpen = ref(false)
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const { items, cursor, load, loading, loadFailed, create, creating, createFailed } =
  props.playlists

async function openCategory(category: Category) {
  selected.value = category
  compact.value = false
  await nextTick()
  const target = content.value?.querySelector<HTMLElement>('#library-' + category)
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
  <aside id="media-library" class="library" :class="{ compact }" aria-labelledby="library-title">
    <header>
      <h2 id="library-title" :class="{ 'screen-reader': compact }">{{ t('library') }}</h2>
      <UiButton id="toggle-media-library" class="icon-button" variant="ghost"
        :aria-expanded="!compact" aria-controls="library-content"
        :aria-label="t(compact ? 'libraryExpand' : 'libraryCollapse')"
        :title="t(compact ? 'libraryExpand' : 'libraryCollapse')"
        @click="compact = !compact">
        <PanelLeftOpen v-if="compact" :size="19" aria-hidden="true" />
        <PanelLeftClose v-else :size="19" aria-hidden="true" />
      </UiButton>
    </header>
    <div v-if="compact" class="rail" role="group" :aria-label="t('libraryCategories')">
      <UiButton v-for="category in categories" :key="category.id" class="icon-button" variant="ghost"
        :aria-label="t(category.title)" :title="t(category.title)" @click="openCategory(category.id)">
        <component :is="category.icon" :size="19" aria-hidden="true" />
      </UiButton>
      <UiButton v-for="playlist in items" :key="playlist.id" class="icon-button" variant="ghost"
        :aria-label="playlist.title" :title="playlist.title" @click="emit('openPlaylist', playlist)">
        <ListMusic :size="18" aria-hidden="true" />
      </UiButton>
    </div>
    <div id="library-content" ref="content" :hidden="compact">
      <template v-if="!compact">
        <div class="filters" role="group" :aria-label="t('libraryCategories')">
          <UiButton variant="ghost" :aria-pressed="selected === 'all'" @click="selected = 'all'">{{ t('libraryAll') }}</UiButton>
          <UiButton v-for="category in categories" :key="category.id" variant="ghost"
            :aria-pressed="selected === category.id" @click="selected = category.id">{{ t(category.title) }}</UiButton>
        </div>
        <template v-for="category in categories" :key="category.id">
          <section v-if="selected === 'all' || selected === category.id" :aria-labelledby="'library-' + category.id">
            <h3 :id="'library-' + category.id" tabindex="-1">
              <component :is="category.icon" :size="17" aria-hidden="true" /> {{ t(category.title) }}
            </h3>
            <template v-if="category.id === 'playlists' && active">
              <UiButton v-if="!formOpen" id="library-new-playlist" class="small-button" variant="ghost" @click="showForm">
                <Plus :size="16" aria-hidden="true" /> {{ t('playlistCreate') }}
              </UiButton>
              <form v-else id="library-create-playlist" @submit.prevent="submitPlaylist">
                <UiField id="playlist-title" v-model="title" :label="t('playlistName')"
                  :max-length="200" :disabled="creating" required />
                <div class="form-actions">
                  <UiButton class="small-button" type="submit" :disabled="creating || !title.trim()">{{ t('playlistSave') }}</UiButton>
                  <UiButton class="small-button" variant="ghost" :disabled="creating" @click="formOpen = false">{{ t('playlistCancel') }}</UiButton>
                </div>
                <p v-if="createFailed" role="alert" class="error">{{ t('playlistCreateError') }}</p>
              </form>
              <ul v-if="items.length">
                <li v-for="playlist in items" :id="'playlist-' + playlist.id" :key="playlist.id">
                  <UiButton class="playlist-link" variant="ghost" @click="emit('openPlaylist', playlist)">
                    <span>{{ playlist.title }}</span>
                    <small>{{ t('playlistItemCount', { count: playlist.item_count }) }}</small>
                  </UiButton>
                </li>
              </ul>
              <p v-else-if="!loading && !loadFailed">{{ t(category.empty) }}</p>
              <p v-if="loading" role="status">{{ t('playlistLoading') }}</p>
              <p v-if="loadFailed" role="alert" class="error">{{ t('playlistLoadError') }}</p>
              <UiButton v-if="cursor || loadFailed" id="library-more-playlists" class="small-button" variant="ghost"
                :disabled="loading" @click="load">
                {{ t(loadFailed ? 'authRetry' : 'catalogMore') }}
              </UiButton>
            </template>
            <p v-else>{{ t(category.empty) }}</p>
          </section>
        </template>
      </template>
    </div>
  </aside>
</template>

<style scoped>
.library {
  min-inline-size: 0;
  overflow: auto;
  padding: var(--space-sm);
  border: 1px solid var(--color-panel-border);
  border-radius: var(--radius-panel);
  background: var(--color-surface);
}
header, h3 { display: flex; align-items: center; gap: var(--space-sm); }
header { justify-content: space-between; padding-inline-start: var(--space-xs); }
h2 { font-size: 1rem; margin: 0; }
.screen-reader { position: absolute; inline-size: 1px; block-size: 1px; overflow: hidden; clip-path: inset(50%); }
.icon-button { padding: 0; inline-size: 2.5rem; min-block-size: 2.5rem; flex: none; }
.compact header { justify-content: center; padding: 0; }
.rail { display: grid; justify-items: center; gap: var(--space-xs); margin-block-start: var(--space-sm); }
.rail button { background: var(--color-field); }
.filters { display: flex; flex-wrap: wrap; gap: var(--space-xs); margin-block: var(--space-sm); }
.filters button { padding: var(--space-xs) var(--space-sm); min-block-size: 2rem; font-size: 0.8rem; }
.filters [aria-pressed='true'] { background: var(--color-selected); }
section { padding: var(--space-sm) var(--space-xs); border-block-start: 1px solid var(--color-panel-border); }
h3, p { margin: 0; font-size: 0.875rem; }
h3 svg { color: var(--color-accent); }
p { margin-block-start: var(--space-xs); color: var(--color-text-secondary); }
.small-button { min-block-size: 2rem; padding: var(--space-xs) var(--space-sm); font-size: 0.875rem; }
form { display: grid; gap: var(--space-sm); margin-block: var(--space-sm); }
.form-actions { display: flex; flex-wrap: wrap; gap: var(--space-xs); }
.error { color: var(--color-error); }
ul { margin: var(--space-xs) 0; padding: 0; list-style: none; }
li { display: grid; gap: var(--space-xs); padding: var(--space-sm); overflow-wrap: anywhere; border-radius: var(--radius-control); }
li:nth-child(odd) { background: var(--color-field); }
.playlist-link { display: grid; justify-items: start; text-align: start; padding: 0; color: var(--color-text-primary); }
small { color: var(--color-text-secondary); }
@media (max-width: 46rem) {
  .compact { display: flex; align-items: center; gap: var(--space-sm); }
  .rail { display: flex; margin-block-start: 0; }
}
</style>
