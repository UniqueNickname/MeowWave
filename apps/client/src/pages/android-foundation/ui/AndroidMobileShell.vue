<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { AndroidRecommendation, AndroidStation, AndroidTrack } from '../../../shared/platform'
import { ChevronLeft, Download, House, LibraryBig, Radio, RefreshCw, Search, Settings, X } from '@lucide/vue'
import { computed, defineAsyncComponent, onMounted, onUnmounted, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import defaultBackground from '../../../shared/background/assets/ambient-aurora.png'
import { androidBackground } from '../../../shared/platform'
import { UiAmbientBackground, UiIconButton } from '../../../shared/ui'
import { provideAndroidArtwork } from '../model/useAndroidArtwork'
import { useAndroidCustomBackground } from '../model/useAndroidCustomBackground'
import { useAndroidDownloads } from '../model/useAndroidDownloads'
import { useAndroidPlayback } from '../model/useAndroidPlayback'
import AndroidAudioSources from './AndroidAudioSources.vue'
import AndroidDownloadSettings from './AndroidDownloadSettings.vue'
import AndroidDownloadsPanel from './AndroidDownloadsPanel.vue'
import AndroidGeneralSettings from './AndroidGeneralSettings.vue'
import AndroidMobilePlayer from './AndroidMobilePlayer.vue'
import AndroidMobileQueue from './AndroidMobileQueue.vue'
import AndroidPersonalLibrary from './AndroidPersonalLibrary.vue'
import AndroidPlayerPanel from './AndroidPlayerPanel.vue'
import AndroidSettingsIndex from './AndroidSettingsIndex.vue'

const props=defineProps<{ username: string, recordings: number, likes: number, playlistCount: number, offline?: boolean, profileIdentity?: string }>()
const emit = defineEmits<{ sync: [] }>()
const AndroidBrowseHome = defineAsyncComponent(() => import('./AndroidBrowseHome.vue'))
const AndroidCatalogCollection = defineAsyncComponent(() => import('./AndroidCatalogCollection.vue'))
const AndroidMobileSearch = defineAsyncComponent(() => import('./AndroidMobileSearch.vue'))
const AndroidPlaylistPage = defineAsyncComponent(() => import('./AndroidPlaylistPage.vue'))
const AndroidRecommendationsHome = defineAsyncComponent(() => import('./AndroidRecommendationsHome.vue'))
const AndroidLyricsPage = defineAsyncComponent(() => import('./AndroidLyricsPage.vue'))
const AndroidListeningPage = defineAsyncComponent(() => import('./AndroidListeningPage.vue'))
const AndroidRecommendationPage = defineAsyncComponent(() => import('./AndroidRecommendationPage.vue'))
const AndroidTrackActions = defineAsyncComponent(() => import('./AndroidTrackActions.vue'))
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const tabs = [{ id: 'home', icon: House }, { id: 'search', icon: Search }, { id: 'library', icon: LibraryBig }, { id: 'radio', icon: Radio }, { id: 'downloads', icon: Download }] as const
type Tab = typeof tabs[number]['id']
type Page = Tab | 'settings' | 'accountSettings' | 'generalSettings' | 'audioSources' | 'liked' | 'saved' | 'playlist' | 'release' | 'artist' | 'full' | 'queue' | 'personal' | 'history' | 'statistics' | 'lyrics'
interface Route { tab: Tab, page: Page, id?: string, title?: string, seedKind?: AndroidStation['seed_kind'], collectionKind?: AndroidRecommendation['kind'], autoPlay?: boolean }
const route = ref<Route>({ tab: 'home', page: 'home' })
const content = ref<HTMLElement>()
const selectedTrack = ref<AndroidTrack>()
const player = useAndroidPlayback()
const downloadPanel = ref<InstanceType<typeof AndroidDownloadsPanel>>()
const downloads = useAndroidDownloads()
const { snapshot, busy, error, control, queue } = player
const { snapshot: files, error: downloadError, busy: downloadBusy, moreBusy, command, more } = downloads
provideAndroidArtwork(() => files.value?.items)
const background=ref('')
const displayedBackground=ref('')
const wallpaper=useAndroidCustomBackground(props.profileIdentity ?? 'default')
const customImage=wallpaper.image
const wallpaperBusy=wallpaper.busy
const wallpaperError=wallpaper.error
const nonDefaultBackground=computed(()=>Boolean(displayedBackground.value && displayedBackground.value!==defaultBackground))
const playBackground=ref(localStorage.getItem(`meowwave.android.background.play.${props.profileIdentity ?? 'default'}`)!=='false')
const pageBackground=ref(localStorage.getItem(`meowwave.android.background.page.${props.profileIdentity ?? 'default'}`)!=='false')
async function resetBackground(){
  if(await wallpaper.reset()){
    playBackground.value=false
    pageBackground.value=false
  }
}
const playlistBackground=ref<{playlist:string,recording:string}>()
const readyBackgrounds = new Map<string,string>()
const sourceBackground=computed(()=>{
  const page=route.value.page
  if(pageBackground.value && page==='release' && route.value.id)return {kind:'release' as const,id:route.value.id}
  if(pageBackground.value && page==='artist' && route.value.id)return {kind:'artist' as const,id:route.value.id}
  // A playlist has no contextual source until its own first ready cover is
  // known. Do not briefly substitute the playing song while metadata loads.
  if (pageBackground.value && page === 'playlist') {
    const cover=playlistBackground.value
    return cover && cover.playlist===route.value.id ? {kind:'recording' as const,id:cover.recording} : undefined
  }
  const id=snapshot.value?.current?.recording_id
  return playBackground.value && id && (snapshot.value?.playing || snapshot.value?.play_when_ready) ? {kind:'recording' as const,id} : undefined
})
const candidate=computed(()=>[background.value,customImage.value,defaultBackground].filter((value):value is string=>Boolean(value)))
watch([playBackground,pageBackground],()=>{
  localStorage.setItem(`meowwave.android.background.play.${props.profileIdentity ?? 'default'}`,String(playBackground.value))
  localStorage.setItem(`meowwave.android.background.page.${props.profileIdentity ?? 'default'}`,String(pageBackground.value))
})
watch([()=>sourceBackground.value?.kind,()=>sourceBackground.value?.id,()=>props.offline],async ([kind,id],old,invalidate)=>{
  let current = true
  let timer: ReturnType<typeof setTimeout> | undefined
  const visible = () => { if (current && !document.hidden && !background.value && kind && id) { clearTimeout(timer); void load() } }
  invalidate(() => { current = false; clearTimeout(timer); document.removeEventListener('visibilitychange', visible) })
  const key = kind && id ? `${kind}:${id}` : undefined
  if (old?.[0] !== kind || old?.[1] !== id) background.value = key ? readyBackgrounds.get(key) ?? '' : ''
  if (!kind || !id || !key) return
  async function load(){
    const result=await androidBackground.read(kind!,id!,props.offline).catch(()=>undefined)
    if(!current)return
    const artwork=result?.result?.artwork
    if (artwork?.startsWith('data:image/webp;base64,')) {
      readyBackgrounds.delete(key!)
      readyBackgrounds.set(key!,artwork)
      // A few already-decoded-ready destinations; no unbounded WebView cache.
      while (readyBackgrounds.size>3) { const first=readyBackgrounds.keys().next().value; if (!first) break; readyBackgrounds.delete(first) }
      background.value=artwork
    }
    else if(!props.offline)timer=setTimeout(()=>{if(current&&!document.hidden)void load()},30000)
  }
  document.addEventListener('visibilitychange', visible)
  await load()
},{immediate:true})
const cover = computed(() => files.value?.items.find(row => row.recording_id === snapshot.value?.current?.recording_id)?.cover)
const navVisible = computed(() => !['full', 'queue', 'lyrics'].includes(route.value.page))
const basePage = computed(() => route.value.page === route.value.tab)
const closeOverlay = computed(() => ['queue', 'lyrics'].includes(route.value.page))
const headerBack = computed(() => !basePage.value || route.value.page === 'downloads' || route.value.page === 'radio')
const title = computed(() => route.value.page === 'accountSettings' ? t('settingsAccount') : route.value.page === 'audioSources' ? t('androidSources.title') : route.value.page === 'generalSettings' ? t('settingsGeneral') : route.value.page === 'lyrics' ? t('androidPersonal.lyricsTitle') : route.value.page === 'personal' ? route.value.seedKind ? t('androidMobile.radio') : t(`androidPersonal.${route.value.collectionKind ?? 'daily_mix'}`) : route.value.page === 'radio' ? t('androidPersonal.stations') : route.value.page === 'history' || route.value.page === 'statistics' ? t(`androidPersonal.${route.value.page}`) : t(route.value.page === 'full' ? 'androidPlayer.title' : route.value.page === 'release' ? 'androidMobile.album' : route.value.page === 'saved' ? 'androidMobile.saved' : `androidMobile.${route.value.page}`))
function go(page: Page, tab = route.value.tab, id?: string, title?: string, personal?: Pick<Route,'seedKind' | 'collectionKind' | 'autoPlay'>) {
  const next = { page, tab, id, title, ...personal }
  if (route.value.page === page && route.value.id === id && route.value.tab === tab) return
  history.pushState({ meowwaveAndroid: next }, '')
  route.value = next
}
function station(row: AndroidStation, autoPlay = false) { go('personal','radio',row.seed_id,row.title ?? t('androidMobile.radio'),{seedKind:row.seed_kind,autoPlay}) }
function collection(row: AndroidRecommendation,title: string) { go('personal',route.value.tab,row.id,title,{collectionKind:row.kind}) }
function artistRadio(id: string, name: string) { go('personal','radio',id,name,{seedKind:'artist'}) }
function trackRadio(row: AndroidTrack) { go('personal','radio',row.id,row.title,{seedKind:'recording'}) }
function pop(event: PopStateEvent) {
  route.value = { ...(event.state?.meowwaveAndroid ?? { tab: 'home', page: 'home' }), autoPlay: false }
}
function back() { history.back() }
watch(route, () => { playlistBackground.value=undefined;selectedTrack.value = undefined; content.value?.scrollTo(0, 0) })
onMounted(() => {
  history.replaceState({ meowwaveAndroid: { tab: 'home', page: 'home' } }, '')
  window.addEventListener('popstate', pop)
})
onUnmounted(() => { window.removeEventListener('popstate', pop); readyBackgrounds.clear() })
</script>

<template>
  <main :class="$style.shell">
    <UiAmbientBackground :candidates="candidate" :default-image="defaultBackground" @displayed="displayedBackground = $event" />
    <header v-if="route.page !== 'full'" :class="[$style.header, { [$style.subheader]: headerBack, [$style['settings-heading']]: route.page === 'generalSettings' || route.page === 'accountSettings' || route.page === 'audioSources' }]">
      <UiIconButton v-if="headerBack" :label="t('androidMobile.back')" :class="$style.back" @click="back">
        <ChevronLeft :size="22" />
      </UiIconButton>
      <h1>{{ title }}</h1>
      <template v-if="route.page === 'home'">
        <button type="button" :class="$style.avatar" :aria-label="t('authAccount')" @click="go('accountSettings')">
          <span>{{ username.slice(0,1).toUpperCase() }}</span>
        </button>
        <UiIconButton :label="t('androidMobile.settings')" @click="go('settings')">
          <Settings :size="24" />
        </UiIconButton>
      </template>
      <UiIconButton v-else-if="route.page === 'library'" :label="t('androidMobile.searchHint')" @click="go('search','search')">
        <Search :size="24" />
      </UiIconButton>
      <UiIconButton v-else-if="route.page === 'downloads'" :label="t('downloadsRefresh')" :disabled="downloadBusy" @click="downloadPanel?.refresh()">
        <RefreshCw :size="21" />
      </UiIconButton>
      <UiIconButton v-else-if="closeOverlay" :label="t('close')" @click="go(route.tab,route.tab)">
        <X :size="24" />
      </UiIconButton>
    </header>
    <div ref="content" :class="[$style.content, { [$style['overlay-content']]: closeOverlay }]">
      <AndroidBrowseHome v-if="route.page === 'home'" :offline="offline" :count="playlistCount" :likes="likes" :downloads="files?.ready_count ?? 0" @station="station" @collection="collection" @radio="go('radio','radio')" @history="go('history')" @track="row => selectedTrack = row" @liked="go('liked')" @saved="go('saved')" @playlists="go('library','library')" @playlist="(id,title)=>go('playlist',route.tab,id,title)" @artist="(id,name)=>go('artist',route.tab,id,name)" @release="(id,title)=>go('release',route.tab,id,title)" />
      <AndroidPersonalLibrary v-else-if="route.page === 'library'" :home="false" :count="playlistCount" :likes="likes" :downloads="files?.ready_count ?? 0" @liked="go('liked')" @saved="go('saved')" @playlists="go('library','library')" @playlist="(id,title) => go('playlist',route.tab,id,title)" @artist="(id,name) => go('artist',route.tab,id,name)" @release="(id,title) => go('release',route.tab,id,title)" />
      <AndroidPlayerPanel v-else-if="route.page === 'liked'" source="liked" :recordings="recordings" :likes="likes" :downloads="files" :download="command" :download-busy="downloadBusy" :player-ready="!!snapshot?.loaded && !busy" :queue="queue" @actions="row => selectedTrack = row" />
      <AndroidMobileSearch v-else-if="route.page === 'search'" @artist="(id,name) => go('artist',route.tab,id,name)" @release="(id,title) => go('release',route.tab,id,title)" @track="row => selectedTrack = row">
        <AndroidPlayerPanel source="catalog" :recordings="recordings" :likes="likes" :downloads="files" :download="command" :download-busy="downloadBusy" :player-ready="!!snapshot?.loaded && !busy" :queue="queue" @actions="row => selectedTrack = row" />
      </AndroidMobileSearch>
      <AndroidCatalogCollection v-else-if="(route.page === 'artist' || route.page === 'release') && route.id" :id="route.id" :key="route.page + route.id" :kind="route.page" :current-recording-id="snapshot?.current?.recording_id" :download-rows="files?.items" :busy="busy || downloadBusy" :queue="queue" :download="command" @artist="(id,name) => go('artist',route.tab,id,name)" @release="(id,title) => go('release',route.tab,id,title)" @actions="row => selectedTrack = row" @radio="artistRadio" />
      <AndroidPlaylistPage v-else-if="route.page === 'saved' || (route.page === 'playlist' && route.id)" :id="route.id ?? ''" :key="route.id ?? route.page" :saved="route.page === 'saved' ? files : undefined" :saved-mode="route.page === 'saved'" :more="more" :more-busy="moreBusy" :download-error="downloadError" :username="username" :current-recording-id="snapshot?.current?.recording_id" :download-rows="files?.items" :queue="queue" :download="command" :busy="busy || downloadBusy" @deleted="back" @actions="row => selectedTrack = row" @cover="id=>playlistBackground = id && route.id ? {playlist:route.id,recording:id} : undefined" />
      <AndroidDownloadsPanel v-else-if="route.page === 'downloads'" ref="downloadPanel" :snapshot="files" :error="downloadError" :busy="downloadBusy" :more-busy="moreBusy" :command="command" :more="more" :refresh="downloads.refresh" :queue="queue" />
      <AndroidSettingsIndex v-else-if="route.page === 'settings'" :username="username" @account="go('accountSettings')" @general="go('generalSettings')" @sources="go('audioSources')" @history="go('history')" @statistics="go('statistics')" />
      <AndroidAudioSources v-else-if="route.page === 'audioSources'" :snapshot="files" :busy="downloadBusy" :error="downloadError" :offline="offline" :command="command" />
      <AndroidGeneralSettings v-else-if="route.page === 'generalSettings'" v-model:play="playBackground" v-model:page="pageBackground" :custom-image="customImage" :non-default="nonDefaultBackground" :busy="wallpaperBusy" :error="wallpaperError" @upload="wallpaper.upload" @reset="resetBackground">
        <AndroidDownloadSettings :snapshot="files" :error="downloadError" :busy="downloadBusy" :command="command" />
      </AndroidGeneralSettings>
      <div v-else-if="route.page === 'accountSettings'">
        <slot name="settings" />
      </div>
      <AndroidRecommendationsHome v-else-if="route.page === 'radio'" radio-only :offline="offline" @station="station" @collection="collection" @radio="go('radio','radio')" />
      <AndroidRecommendationPage v-else-if="route.page === 'personal' && route.id" :id="route.id" :key="route.id + (route.seedKind ?? route.collectionKind)" :title="route.title ?? ''" :kind="route.collectionKind" :seed-kind="route.seedKind" :current-recording-id="snapshot?.current?.recording_id" :download-rows="files?.items" :auto-play="route.autoPlay" :offline="offline" :busy="busy" :queue="queue" @actions="row => selectedTrack = row" @saved="emit('sync')" @release="(id,title) => go('release',route.tab,id,title)" />
      <AndroidListeningPage v-else-if="route.page === 'history' || route.page === 'statistics'" :key="route.page" :mode="route.page" :busy="busy" :offline="offline" :queue="queue" :download-summary="files" />
      <AndroidLyricsPage v-else-if="route.page === 'lyrics'" :snapshot="snapshot" :offline="offline" :control="control" />
      <AndroidMobilePlayer v-else-if="route.page === 'full'" :snapshot="snapshot" :busy="busy" :error="error" :full="true" :cover="cover" :control="control" @close="back" @queue="go('queue')" @lyrics="go('lyrics')" @actions="row => selectedTrack = row" />
      <AndroidMobileQueue v-else-if="route.page === 'queue'" :snapshot="snapshot" :busy="busy" :control="control" :offline="offline" :queue="queue" @actions="row => selectedTrack = row" />
    </div>
    <div v-if="route.page !== 'full'" :class="$style.bottom">
      <AndroidMobilePlayer :snapshot="snapshot" :busy="busy" :error="error" :full="false" :cover="cover" :control="control" @open="go('full')" @queue="go('queue')" />
      <nav v-if="navVisible" :class="$style.nav" :aria-label="t('androidMobile.library')">
        <button v-for="tab in tabs" :key="tab.id" type="button" :aria-current="route.tab === tab.id ? 'page' : undefined" :class="$style.tab" @click="go(tab.id,tab.id)">
          <span><component :is="tab.icon" :size="22" /></span><span>{{ t(`androidMobile.${tab.id}`) }}</span>
        </button>
      </nav>
    </div>
    <AndroidTrackActions v-if="selectedTrack" :key="selectedTrack.id" :track="selectedTrack" :ready="files?.items.some(row => row.recording_id === selectedTrack?.id && row.state === 'ready')" :download="command" @close="selectedTrack = undefined" @play="queue({source:'single',recording_id:selectedTrack.id}); selectedTrack = undefined" @insert="action => { if (selectedTrack) control({action,recording_id:selectedTrack.id}); selectedTrack = undefined }" @artist="(id,name) => go('artist',route.tab,id,name)" @release="(id,title) => go('release',route.tab,id,title)" @radio="trackRadio" />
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
  padding-inline: 16px 10px;
  min-block-size: 52px;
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
  min-block-size: 46px;
  min-inline-size: 46px;
  color: var(--color-text-primary);
}

.subheader {
  min-block-size: 66px;
  padding-inline-start: 4px;
  padding-block-end: 8px;
}

.subheader .back {
  margin-inline-end: 4px;
}

.settings-heading h1 {
  @include type.text-style(section);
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
  background: var(--ag-mobile-avatar-fill);
  border-radius: 50%;

  @include type.text-weight(bold);
}

.content {
  grid-row: 2;
  z-index: 1;
  min-inline-size: 0;
  overflow: auto;
  padding: 0 16px 14px;
  overscroll-behavior: contain;
}

.overlay-content {
  display: flex;
  flex-direction: column;
  align-items: stretch;
}

.bottom {
  grid-row: 3;
  z-index: 2;
  display: grid;
  gap: 4px;
  padding: 0 16px;
}

.nav {
  display: grid;
  grid-template-columns: repeat(5,minmax(0,1fr));
  margin-inline: -16px;
  min-block-size: 60px;
  background: transparent;
}

.tab {
  display: grid;
  place-items: center;
  align-content: center;
  gap: 2px;
  min-inline-size: 0;
  min-block-size: 60px;
  padding: 2px;
  border: 0;
  background: transparent;
  color: var(--color-text-secondary);

  @include type.text-style(label);
  @include type.text-weight(semibold);
}

.tab > span:first-child {
  display: grid;
  place-items: center;
  inline-size: 50px;
  block-size: 31px;
  border-radius: 20px;
}

.tab[aria-current='page'] {
  color: var(--color-accent);

  @include type.text-weight(bold);
}

.tab[aria-current='page'] > span:first-child {
  background: var(--ag-mobile-row-active);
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

</style>
