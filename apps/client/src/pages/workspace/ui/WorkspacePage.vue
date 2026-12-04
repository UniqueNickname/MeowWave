<script setup lang="ts">
import { House, ListMusic, Search, Settings, UserRound } from '@lucide/vue'
import { onMounted, onUnmounted, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { usePlaybackQueue } from '../../../entities/playback-queue'
import type { AccountSession } from '../../../features/account-session'
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { Account, CatalogFilter, CatalogTrack } from '../../../shared/platform'
import { readPreference, writePreference } from '../../../shared/preferences'
import { BrandMark, UiButton, UiField } from '../../../shared/ui'
import { PlaybackPanel } from '../../../widgets/playback-panel'
import { LibraryPanel } from '../../../widgets/library-panel'
import { LocalPlayer } from '../../../widgets/local-player'
import type { WorkspaceSection } from '../model/section'
import { useCatalog } from '../model/useCatalog'
import CatalogResults from './CatalogResults.vue'

const { account, session, section } = defineProps<{ account: Account; session: AccountSession; section: WorkspaceSection }>()
const emit = defineEmits<{ navigate: [section: WorkspaceSection] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const searchField = ref<InstanceType<typeof UiField>>()
const query = ref('')
const { view, items, cursor, loading, error, load, show } = useCatalog(session.loadProfile)
const queueOpen = ref(true)
const queueTab = ref<'queue' | 'recent'>('queue')
const localPlayer = ref(false)
const libraryPreference = 'meowwave.library-compact'
const libraryCompact = ref(readPreference(libraryPreference) === 'true')
const queue = usePlaybackQueue(() => ({ userId: account.id, serverUrl: session.serverUrl.value }))
const { items: queueItems, saveFailed } = queue

function enqueue(track: CatalogTrack) {
  queue.add(track)
  queueOpen.value = true
  queueTab.value = 'queue'
}

function search() {
  const term = query.value.trim()
  if (!term) {
    home()
    return
  }
  const filter = view.value.kind === 'search' ? view.value.filter : undefined
  show({ kind: 'search', query: term, ...(filter ? { filter } : {}) })
  emit('navigate', 'catalog')
}

function filterResults(filter?: CatalogFilter) {
  if (view.value.kind === 'search' && filter !== view.value.filter) {
    show({ kind: 'search', query: view.value.query, ...(filter ? { filter } : {}) })
  }
}

function home() {
  query.value = ''
  show({ kind: 'recent' })
}

function openHome() {
  home()
  emit('navigate', 'catalog')
}

function handleSearchShortcut(event: KeyboardEvent) {
  if (!(event.ctrlKey || event.metaKey) || event.altKey || event.key.toLowerCase() !== 'k') return
  if (!searchField.value) return
  if (event.target instanceof HTMLElement && (event.target.isContentEditable || event.target.matches('input, textarea, select'))) return
  event.preventDefault()
  searchField.value.focus()
}

watch(() => account.status, (status) => {
  if (status === 'active') home()
}, { immediate: true })
watch(libraryCompact, (compact) => writePreference(libraryPreference, String(compact)))
onMounted(() => window.addEventListener('keydown', handleSearchShortcut))
onUnmounted(() => window.removeEventListener('keydown', handleSearchShortcut))
</script>

<template>
  <div class="workspace" :class="{ 'with-queue': queueOpen && account.status === 'active', 'with-player': localPlayer, 'library-compact': libraryCompact }">
    <header class="topbar">
      <div class="wordmark"><BrandMark /> MeowWave</div>
      <form v-if="account.status === 'active'" id="catalog-search" role="search" class="search" @submit.prevent="search">
        <UiButton class="home-button" variant="ghost" :aria-label="t('home')" @click="openHome">
          <House :size="20" aria-hidden="true" />
        </UiButton>
        <UiField
          id="catalog-query"
          ref="searchField"
          v-model="query"
          type="search"
          :label="t('catalogQuery')"
          :max-length="200"
          autocomplete="off"
          inline-label
          key-shortcut="Control+K"
        >
          <template #icon><Search :size="18" /></template>
        </UiField>
        <UiButton type="submit" class="search-button" variant="ghost">{{ t('catalogSubmit') }}</UiButton>
      </form>
      <nav class="navigation" :aria-label="t('appNavigation')">
        <UiButton
          v-if="account.status === 'active'"
          id="toggle-playback-panel"
          variant="ghost"
          :aria-label="t('playbackPanel')"
          :title="t('playbackPanel')"
          :aria-expanded="queueOpen"
          aria-controls="playback-panel"
          @click="queueOpen = !queueOpen"
        >
          <ListMusic :size="19" aria-hidden="true" />
        </UiButton>
        <UiButton id="open-settings" variant="ghost" :aria-current="section === 'settings' ? 'page' : undefined"
          @click="$emit('navigate', 'settings')">
          <Settings :size="19" aria-hidden="true" /> {{ t('settings') }}
        </UiButton>
        <UiButton id="open-account" variant="ghost" :aria-current="section === 'account' ? 'page' : undefined"
          @click="$emit('navigate', 'account')">
          <UserRound :size="19" aria-hidden="true" /> {{ t('authAccount') }}
        </UiButton>
      </nav>
    </header>
    <LibraryPanel :key="account.id" v-model="libraryCompact"
      :active="account.status === 'active'" @expired="session.loadProfile" />
    <main class="main">
      <header class="workspace-heading">
        <h1 id="workspace-heading" tabindex="-1">
          {{ t(section === 'account' ? 'authAccount' : section === 'settings' ? 'settings' : view.kind === 'search' ? 'catalogResults' : 'home') }}
        </h1>
      </header>
      <CatalogResults
        v-if="section === 'catalog' && account.status === 'active'"
        :view="view"
        :items="items"
        :cursor="cursor"
        :loading="loading"
        :error="error"
        @filter="filterResults"
        @more="load"
        @enqueue="enqueue"
      />
      <div v-else-if="section !== 'catalog'" class="page-content"><slot /></div>
    </main>
    <PlaybackPanel
      v-if="account.status === 'active'"
      v-show="queueOpen"
      v-model="queueTab"
      :items="queueItems"
      :save-failed="saveFailed"
      @move="queue.move"
      @remove="queue.remove"
    />
    <LocalPlayer v-if="account.status === 'active'" @available="localPlayer = $event" />
  </div>
</template>

<style scoped>
.workspace {
  --library-width: clamp(11rem, 18vw, 19rem);
  display: grid;
  grid-template-columns: var(--library-width) minmax(0, 1fr);
  grid-template-rows: auto minmax(0, 1fr);
  block-size: 100vh;
  block-size: 100dvh;
  gap: var(--space-sm);
  padding: var(--space-sm);
}
.workspace.library-compact { --library-width: 3.75rem; }
.workspace.with-queue { grid-template-columns: var(--library-width) minmax(0, 3fr) minmax(14rem, 1.15fr); }
.workspace.with-player { grid-template-rows: auto minmax(0, 1fr) auto; }
.topbar { grid-column: 1 / -1; display: flex; justify-content: space-between; align-items: center; gap: var(--space-sm); padding-inline: var(--space-md); }
.search { display: grid; grid-template-columns: auto minmax(0, 1fr) auto; align-items: center; gap: var(--space-xs); inline-size: min(100%, 38rem); min-inline-size: 0; }
.home-button { padding-inline: var(--space-sm); }
.navigation, .wordmark { display: flex; align-items: center; gap: var(--space-sm); }
.navigation { flex-wrap: wrap; }
[aria-current='page'] { background: var(--color-selected); }
.wordmark { font-weight: 730; font-size: 1.14rem; }
.wordmark > :first-child { font-size: 1.8rem; }
.main {
  overflow: auto;
  border: 1px solid var(--color-panel-border);
  border-radius: var(--radius-panel);
  min-inline-size: 0;
  display: flex;
  flex-direction: column;
  background: var(--color-elevated);
}
.workspace-heading {
  padding: clamp(1rem, 3vw, 2rem);
  background: var(--fill-workspace-header) var(--color-surface);
  border-block-end: 1px solid var(--color-panel-border);
}
h1 { margin: 0; font-size: clamp(1.7rem, 4vw, 2.45rem); letter-spacing: -0.035em; }
.page-content { inline-size: min(100%, 48rem); padding: clamp(1rem, 3vw, 2rem); }
@media (max-width: 46rem) {
  .workspace, .workspace.with-queue, .workspace.with-player { block-size: auto; min-block-size: 100dvh; grid-template-columns: minmax(0, 1fr); grid-template-rows: auto auto minmax(18rem, 1fr); }
  .topbar { flex-wrap: wrap; }
  .search { order: 1; inline-size: 100%; }
}
</style>
