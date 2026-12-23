<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { AndroidTrack } from '../../../shared/platform'
import { ArrowLeft, Download, House, LibraryBig, Radio, Search, Settings } from '@lucide/vue'
import { computed, defineAsyncComponent, onMounted, onUnmounted, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import defaultBackground from '../../../shared/background/assets/ambient-aurora.png'
import { UiAmbientBackground, UiIconButton } from '../../../shared/ui'
import { provideAndroidArtwork } from '../model/useAndroidArtwork'
import { useAndroidDownloads } from '../model/useAndroidDownloads'
import { useAndroidPlayback } from '../model/useAndroidPlayback'
import AndroidDownloadsPanel from './AndroidDownloadsPanel.vue'
import AndroidMobilePlayer from './AndroidMobilePlayer.vue'
import AndroidMobileQueue from './AndroidMobileQueue.vue'
import AndroidPersonalLibrary from './AndroidPersonalLibrary.vue'
import AndroidPlayerPanel from './AndroidPlayerPanel.vue'

defineProps<{ username: string, recordings: number, likes: number, playlistCount: number }>()
const AndroidCatalogCollection = defineAsyncComponent(() => import('./AndroidCatalogCollection.vue'))
const AndroidMobileSearch = defineAsyncComponent(() => import('./AndroidMobileSearch.vue'))
const AndroidPlaylistPage = defineAsyncComponent(() => import('./AndroidPlaylistPage.vue'))
const AndroidTrackActions = defineAsyncComponent(() => import('./AndroidTrackActions.vue'))
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const tabs = [{ id: 'home', icon: House }, { id: 'search', icon: Search }, { id: 'library', icon: LibraryBig }, { id: 'radio', icon: Radio }, { id: 'downloads', icon: Download }] as const
type Tab = typeof tabs[number]['id']
type Page = Tab | 'settings' | 'liked' | 'saved' | 'playlist' | 'release' | 'artist' | 'full' | 'queue'
interface Route { tab: Tab, page: Page, id?: string, title?: string }
const route = ref<Route>({ tab: 'home', page: 'home' })
const content = ref<HTMLElement>()
const selectedTrack = ref<AndroidTrack>()
provideAndroidArtwork()
const player = useAndroidPlayback()
const downloads = useAndroidDownloads()
const { snapshot, busy, error, control, queue } = player
const { snapshot: files, error: downloadError, busy: downloadBusy, moreBusy, command, more } = downloads
const cover = computed(() => files.value?.items.find(row => row.recording_id === snapshot.value?.current?.recording_id)?.cover)
const navVisible = computed(() => !['full', 'queue'].includes(route.value.page))
const basePage = computed(() => route.value.page === route.value.tab)
const title = computed(() => t(route.value.page === 'full' ? 'androidPlayer.title' : route.value.page === 'release' ? 'androidMobile.album' : route.value.page === 'saved' ? 'androidMobile.saved' : `androidMobile.${route.value.page}`))
function go(page: Page, tab = route.value.tab, id?: string, title?: string) {
  const next = { page, tab, id, title }
  if (route.value.page === page && route.value.id === id && route.value.tab === tab) return
  history.pushState({ meowwaveAndroid: next }, '')
  route.value = next
}
function pop(event: PopStateEvent) {
  route.value = event.state?.meowwaveAndroid ?? { tab: 'home', page: 'home' }
}
function back() { history.back() }
watch(route, () => { selectedTrack.value = undefined; content.value?.scrollTo(0, 0) })
onMounted(() => {
  history.replaceState({ meowwaveAndroid: { tab: 'home', page: 'home' } }, '')
  window.addEventListener('popstate', pop)
})
onUnmounted(() => window.removeEventListener('popstate', pop))
</script>

<template>
  <main :class="$style.shell">
    <UiAmbientBackground :candidates="[defaultBackground]" :default-image="defaultBackground" />
    <header v-if="route.page !== 'full'" :class="$style.header">
      <UiIconButton v-if="!basePage" :label="t('androidMobile.back')" @click="back">
        <ArrowLeft />
      </UiIconButton>
      <h1>{{ title }}</h1>
      <button v-if="basePage" type="button" :class="$style.avatar" :aria-label="t('authAccount')" @click="go('settings')">
        <span>{{ username.slice(0,1).toUpperCase() }}</span>
      </button>
      <UiIconButton v-if="basePage" :label="t('androidMobile.settings')" @click="go('settings')">
        <Settings :size="22" />
      </UiIconButton>
    </header>
    <div ref="content" :class="$style.content">
      <AndroidPersonalLibrary v-if="route.page === 'home' || route.page === 'library'" :key="route.page" :home="route.page === 'home'" :count="playlistCount" :likes="likes" :downloads="files?.ready_count ?? 0" @liked="go('liked')" @saved="go('saved')" @playlists="go('library','library')" @playlist="(id,title) => go('playlist',route.tab,id,title)" @artist="(id,name) => go('artist',route.tab,id,name)" @release="(id,title) => go('release',route.tab,id,title)" />
      <AndroidPlayerPanel v-else-if="route.page === 'liked'" source="liked" :recordings="recordings" :likes="likes" :downloads="files" :download="command" :download-busy="downloadBusy" :player-ready="!!snapshot?.loaded && !busy" :queue="queue" @actions="row => selectedTrack = row" />
      <AndroidMobileSearch v-else-if="route.page === 'search'" @artist="(id,name) => go('artist',route.tab,id,name)" @release="(id,title) => go('release',route.tab,id,title)" @track="row => selectedTrack = row">
        <AndroidPlayerPanel source="catalog" :recordings="recordings" :likes="likes" :downloads="files" :download="command" :download-busy="downloadBusy" :player-ready="!!snapshot?.loaded && !busy" :queue="queue" @actions="row => selectedTrack = row" />
      </AndroidMobileSearch>
      <AndroidCatalogCollection v-else-if="(route.page === 'artist' || route.page === 'release') && route.id" :id="route.id" :key="route.page + route.id" :kind="route.page" :busy="busy || downloadBusy" :queue="queue" :download="command" @artist="(id,name) => go('artist',route.tab,id,name)" @release="(id,title) => go('release',route.tab,id,title)" @actions="row => selectedTrack = row" />
      <AndroidPlaylistPage v-else-if="route.page === 'playlist' && route.id" :id="route.id" :key="route.id" :queue="queue" :download="command" :busy="busy || downloadBusy" @deleted="back" @actions="row => selectedTrack = row" />
      <AndroidDownloadsPanel v-else-if="route.page === 'downloads' || route.page === 'saved'" :snapshot="files" :ready-only="route.page === 'saved'" :error="downloadError" :busy="downloadBusy" :more-busy="moreBusy" :command="command" :more="more" :queue="queue" />
      <div v-else-if="route.page === 'settings'">
        <slot name="settings" />
      </div>
      <p v-else-if="route.page === 'radio'" role="status">
        {{ t('androidMobile.radioPending') }}
      </p>
      <AndroidMobilePlayer v-else-if="route.page === 'full'" :snapshot="snapshot" :busy="busy" :error="error" :full="true" :cover="cover" :control="control" @close="back" @queue="go('queue')" />
      <AndroidMobileQueue v-else-if="route.page === 'queue'" :snapshot="snapshot" :busy="busy" :control="control" />
    </div>
    <div v-if="route.page !== 'full'" :class="$style.bottom">
      <AndroidMobilePlayer :snapshot="snapshot" :busy="busy" :error="error" :full="false" :cover="cover" :control="control" @open="go('full')" @queue="go('queue')" />
      <nav v-if="navVisible" :class="$style.nav" :aria-label="t('androidMobile.library')">
        <button v-for="tab in tabs" :key="tab.id" type="button" :aria-current="route.tab === tab.id ? 'page' : undefined" :class="$style.tab" @click="go(tab.id,tab.id)">
          <span><component :is="tab.icon" :size="22" /></span><span>{{ t(`androidMobile.${tab.id}`) }}</span>
        </button>
      </nav>
    </div>
    <AndroidTrackActions v-if="selectedTrack" :key="selectedTrack.id" :track="selectedTrack" :ready="files?.items.some(row => row.recording_id === selectedTrack?.id && row.state === 'ready')" :download="command" @close="selectedTrack = undefined" @play="queue({source:'single',recording_id:selectedTrack.id}); selectedTrack = undefined" @insert="action => { if (selectedTrack) control({action,recording_id:selectedTrack.id}); selectedTrack = undefined }" @artist="(id,name) => go('artist',route.tab,id,name)" @release="(id,title) => go('release',route.tab,id,title)" />
  </main>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.shell {
  position: relative;
  isolation: isolate;
  display: grid;
  grid-template-rows: auto minmax(0,1fr) auto;
  block-size: 100vh;
  min-inline-size: 0;
  overflow: hidden;

  @supports (height: 100dvh) {
    block-size: 100dvh;
  }

  @include type.text-legacy-webview-fallback;
}

.header {
  grid-row: 1;
  z-index: 1;
  display: flex;
  align-items: center;
  gap: 0;
  padding-inline: 16px;
  min-block-size: 60px;
}

.header h1 {
  flex: 1;
  min-inline-size: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  margin: 0;

  @include type.text-heading(title);
}

.header button {
  min-block-size: 48px;
  min-inline-size: 48px;
}

.avatar {
  display: grid;
  place-items: center;
  padding: 0;
  background: transparent;
  border: 0;
}

.avatar span {
  display: grid;
  place-items: center;
  inline-size: 34px;
  block-size: 34px;
  color: var(--color-on-accent);
  background: var(--fill-accent);
  border-radius: 50%;

  @include type.text-weight(bold);
}

.content {
  grid-row: 2;
  z-index: 1;
  min-inline-size: 0;
  overflow: auto;
  padding: 0 16px 16px;
  overscroll-behavior: contain;
}

.bottom {
  grid-row: 3;
  z-index: 2;
  display: grid;
  gap: 4px;
  padding: 0 16px 4px;
}

.nav {
  display: grid;
  grid-template-columns: repeat(5,minmax(0,1fr));
  margin-inline: -16px;
  min-block-size: 60px;
  background: var(--color-background);
}

.tab {
  display: grid;
  place-items: center;
  align-content: center;
  gap: 2px;
  min-inline-size: 0;
  min-block-size: 56px;
  padding: 2px;
  border: 0;
  background: transparent;
  color: var(--color-text-secondary);

  @include type.text-style(label);
}

.tab > span:first-child {
  display: grid;
  place-items: center;
  inline-size: 48px;
  block-size: 32px;
  border-radius: 20px;
}

.tab[aria-current='page'] {
  color: var(--color-accent);

  @include type.text-weight(bold);
}

.tab[aria-current='page'] > span:first-child {
  background: var(--color-selected);
}

@media (width <= 360px) {
  .tab {
    @include type.text-style(compact);
  }

  .tab > span:last-child {
    white-space: normal;
    overflow-wrap: anywhere;
  }
}

.header > * + * {
  margin-inline-start: 4px;
}
</style>
