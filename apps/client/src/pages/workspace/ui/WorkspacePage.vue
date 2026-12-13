<script setup lang="ts">
import type { AccountSession } from '../../../features/account-session'
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { Account, CatalogDestination, CatalogFilter, CatalogTrack, CatalogView, DiscoveryDestination, Playlist } from '../../../shared/platform'
import type { RadioLaunchSeed } from '../../../shared/platform/recommendations'
import type { WorkspaceSection } from '../model/section'
import { ListMusic } from '@lucide/vue'
import { computed, nextTick, onMounted, onUnmounted, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { useRoute, useRouter } from 'vue-router'
import { provideTrackMetadata } from '../../../entities/catalog-entry'
import { provideDiscoveryCredits, usePlaybackQueue } from '../../../entities/playback-queue'
import { provideAlbumDownloadQueue } from '../../../features/discover-music'
import { DownloadsPanel } from '../../../features/manage-downloads'
import { usePlaylists } from '../../../features/manage-playlists'
import { CollectionHistoryShelf, RadioPage, RadioStationsPage, RecommendationCollectionPage, RecommendationHome } from '../../../features/recommendations'
import { collectionListeningContext, insertPlaylistTrack, readPlaylistItems, requiresProfileRefresh } from '../../../shared/platform'
import { setLessLikeThis } from '../../../shared/platform/recommendations'
import { readPreference, writePreference } from '../../../shared/preferences'
import { notify, UiButton, UiIconButton } from '../../../shared/ui'
import { LibraryPanel } from '../../../widgets/library-panel'
import { LocalPlayer } from '../../../widgets/local-player'
import { PlaybackPanel } from '../../../widgets/playback-panel'
import { isLibrarySection } from '../model/section'
import { useCatalog } from '../model/useCatalog'
import { useCurrentRecommendationRoute } from '../model/useCurrentRecommendationRoute'
import { usePlaylistArtwork } from '../model/usePlaylistArtwork'
import { useWorkspaceScroll } from '../model/useWorkspaceScroll'
import { useWorkspaceTrackMenu } from '../model/useWorkspaceTrackMenu'
import { catalogLocation, playlistLocation, readCatalogRoute, readRadioRoute, readRecommendationRoute } from '../model/workspaceRouter'
import CatalogResults from './CatalogResults.vue'
import HomePlaylistShelf from './HomePlaylistShelf.vue'
import LibraryBrowse from './LibraryBrowse.vue'
import PlaylistTracks from './PlaylistTracks.vue'
import TrackActionDialog from './TrackActionDialog.vue'
import WorkspaceHeading from './WorkspaceHeading.vue'
import WorkspaceTopbar from './WorkspaceTopbar.vue'

const { account, session, section, updateLibrary, libraryRevision } = defineProps<{ account: Account; session: AccountSession; section: WorkspaceSection; updateLibrary: () => Promise<void>; libraryRevision: number }>()
const emit = defineEmits<{ navigate: [section: WorkspaceSection, replace?: boolean] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const topbar = ref<InstanceType<typeof WorkspaceTopbar>>()
const workspaceHeading = ref<InstanceType<typeof WorkspaceHeading>>()
const query = ref('')
const searchRevision = ref(0)
const homeRevision = ref(0)
const { view, items, cursor, cached: cachedCatalog, loading, error, load, show, refresh: refreshCatalog, navigate: navigateCatalog, invalidateHistory, likesPending, likeSaving, likeError, likeState, toggleLike } = useCatalog(session.loadProfile, updateLibrary)
const rightPanel = ref<'queue' | 'lyrics' | null>(null)
const queueTab = ref<'queue' | 'recent'>('queue')
const localPlayer = ref(false)
const player = ref<InstanceType<typeof LocalPlayer>>()
const albumDownloads = provideAlbumDownloadQueue(
  () => JSON.stringify([session.serverUrl.value, account.id, account.status]),
  () => player.value?.queuedDownloads ?? [],
  () => player.value?.downloadItems ?? [],
  () => player.value?.downloading ?? false,
)
const albumRows = albumDownloads.rows
const pendingDownloadIds = computed(() => new Set([
  ...(player.value?.pendingIds ?? []),
  ...albumRows.value.flatMap(row => row.recording_id && row.phase !== 'retry' ? [row.recording_id] : []),
]))
const libraryPreference = 'meowwave.library-compact'
const artistRevision = ref(0)
const albumRevision = ref(0)
const libraryCompact = ref(readPreference(libraryPreference) !== 'false')
provideDiscoveryCredits()
const metadataStore = provideTrackMetadata(() => JSON.stringify([session.serverUrl.value, account.id]), () => libraryRevision)
const queue = usePlaybackQueue(() => ({ userId: account.id, serverUrl: session.serverUrl.value }), metadataStore)
const { items: queueItems, saveFailed } = queue
const playlists = usePlaylists(() => account.status === 'active', session.loadProfile, updateLibrary)
const { cached: cachedPlaylists } = playlists
const playlistChoices = computed(() => playlists.items.value.filter((playlist) => !playlist.creation_status))
const selectedPlaylist = ref<Playlist>()
const collectionSubtitle = ref('')
const coverCards = computed(() => selectedPlaylist.value
  ? [selectedPlaylist.value, ...playlists.items.value.filter(item => item.id !== selectedPlaylist.value?.id)]
  : playlists.items.value)
const libraryPlaylistArtwork = usePlaylistArtwork(
  () => JSON.stringify([session.serverUrl.value, account.id]),
  () => coverCards.value,
)
const playlistArtwork = computed(() => selectedPlaylist.value ? libraryPlaylistArtwork(selectedPlaylist.value.id) : null)
watch([() => selectedPlaylist.value?.id, () => view.value.kind, () => 'id' in view.value ? view.value.id : undefined], () => {
  collectionSubtitle.value = ''
}, { immediate: true, flush: 'sync' })
const router = useRouter()
const route = useRoute()
const recommendationRoute = computed(() => readRecommendationRoute(route))
const radioRoute = computed(() => readRadioRoute(route))
const radioStation = computed(() => !radioRoute.value || (player.value?.radioView.seedKind === radioRoute.value.kind && player.value?.radioView.seedId === radioRoute.value.id) ? player.value?.radioView : undefined)
useCurrentRecommendationRoute(route, router, () => account.status)
const mainScroll = ref<HTMLElement>()
const { isHistoryNavigation } = useWorkspaceScroll(mainScroll)
const canBack = computed(() => Boolean(route.fullPath && router.options.history.state.back))
const canForward = computed(() => Boolean(route.fullPath && router.options.history.state.forward))
let pendingPlaylist: Playlist | undefined
let pendingView: CatalogView | undefined
const pendingTrack = ref<CatalogTrack>()
const targetPlaylist = ref('')
const adding = ref(false)
const addError = ref<keyof Messages>()
let pendingInsert: { playlist: Playlist; trackId: string; itemId: string; operationId: string; cached: boolean } | undefined
let loadedRevision = 0

watch([() => libraryRevision, playlists.loading], ([revision, busy]) => {
  if (busy || loadedRevision === revision) return
  loadedRevision = revision
  invalidateHistory()
  void playlists.load(true)
  if (!selectedPlaylist.value && ['liked', 'saved_albums'].includes(view.value.kind) && !loading.value) void refreshCatalog()
})

function refreshPlaylist(playlist: Playlist) {
  playlists.update(playlist)
  if (selectedPlaylist.value?.id === playlist.id) selectedPlaylist.value = playlist
}

async function removePlaylist(playlist: Playlist, operationId: string, cached: boolean) {
  if (!await playlists.remove(playlist, operationId, cached)) return
  if (selectedPlaylist.value?.id !== playlist.id) return
  selectedPlaylist.value = undefined
  if (section !== 'catalog') return
  await router.replace({ name: 'catalog' })
  await nextTick()
  workspaceHeading.value?.focus()
}

function albumChanged() {
  albumRevision.value++
  void updateLibrary().catch(() => {})
}

function artistChanged() {
  artistRevision.value++
  void updateLibrary().catch(() => {})
}

function openPlaylist(playlist: Playlist) {
  if (route.name === 'playlist' && route.params.id === playlist.id) {
    refreshPlaylist(playlist)
    return
  }
  pendingPlaylist = playlist
  void router.push(playlistLocation(playlist.id))
}

function openLikedTracks(kind: 'liked' | 'saved_albums' = 'liked') {
  openView({ kind })
}

function pickPlaylist(track: CatalogTrack) {
  pendingTrack.value = track
  targetPlaylist.value = playlistChoices.value[0]?.id ?? ''
  addError.value = undefined
}

async function addToPlaylist() {
  const playlist = playlistChoices.value.find((choice) => choice.id === targetPlaylist.value)
  const track = pendingTrack.value
  if (!playlist || !track || adding.value) return
  if (pendingInsert?.playlist.id !== playlist.id || pendingInsert.trackId !== track.id) {
    if (cachedPlaylists.value && !cachedCatalog.value) return
    pendingInsert = { playlist, trackId: track.id, itemId: crypto.randomUUID(), operationId: crypto.randomUUID(), cached: cachedPlaylists.value }
  }
  adding.value = true
  addError.value = undefined
  try {
    const updated = await insertPlaylistTrack(playlist.id, pendingInsert.operationId, {
      action: 'insert', item_id: pendingInsert.itemId, recording_id: track.id, base_version: pendingInsert.playlist.revision,
    }, pendingInsert.cached)
    playlists.update(updated)
    pendingInsert = undefined
    openPlaylist(updated)
  } catch (reason) {
    if (reason === 'SYNC_CONFLICT') {
      pendingInsert = undefined
      addError.value = 'playlistChanged'
      try {
        const page = await readPlaylistItems(playlist.id, null, null)
        playlists.update(page.playlist)
      } catch {
        addError.value = 'playlistLoadError'
      }
    } else {
      addError.value = 'playlistAddError'
      if (requiresProfileRefresh(reason)) void session.loadProfile()
    }
  } finally {
    adding.value = false
  }
}

function openQueuedRecording(id: string) {
  const item = queueItems.value.find(item => item.id === id)
  if (item) void player.value?.openRecording(item.recording, item.id)
}

function enqueue(track: CatalogTrack) {
  queue.add(track)
  rightPanel.value = 'queue'
  queueTab.value = 'queue'
}

function startRadio(kind: RadioLaunchSeed, id: string, title?: string, navigate = true) {
  if (!localPlayer.value || !player.value) return
  rightPanel.value = null
  pendingTrack.value = undefined
  if (navigate) void router.push({ name: 'radio-seed', params: { kind, id }, query: { title } })
  void player.value.startRadio(kind, id, title)
  if (navigate) void nextTick(() => workspaceHeading.value?.focus())
}

const trackMenu = useWorkspaceTrackMenu({
  openCatalog, pickPlaylist,
  enqueue: (track, next) => {
    if (player.value && (player.value.contextItems.length || track.kind !== 'catalog' || player.value.activeQueueId)) player.value.enqueueTrack(track, next)
    else if (track.kind === 'catalog') queue.add(track.recording, next)
    rightPanel.value = 'queue'
    queueTab.value = 'queue'
  },
})

function startTrackRadio(id: string) {
  const title = trackMenu.target.value?.title
  trackMenu.close()
  startRadio('recording', id, title)
}

async function lessLikeThis(id: string) {
  trackMenu.close()
  try {
    await setLessLikeThis(id)
    notify.success(t('recommendationLessSaved'))
  } catch {
    notify.error(t('recommendationLoadError'))
  }
}

function search() {
  const term = query.value.trim()
  if (!term) {
    openHome()
    return
  }
  openView({ kind: 'search', query: term })
}

function filterResults(filter?: CatalogFilter) {
  if (view.value.kind === 'search' && filter !== view.value.filter) {
    openView({ kind: 'search', query: view.value.query, ...(filter ? { filter } : {}) })
  }
}

function openView(destination: CatalogView) {
  const target = catalogLocation(destination)
  if (router.resolve(target).fullPath === route.fullPath) {
    if (destination.kind === 'recent') homeRevision.value++
    if (destination.kind === 'search') searchRevision.value++
    show(destination)
    return
  }
  pendingView = destination
  void router.push(target)
}

function openCatalog(destination: CatalogDestination | DiscoveryDestination) {
  openView(destination)
}

function openHome() {
  openView({ kind: 'recent' })
}

watch([() => route.fullPath, () => route.name, () => account.status, () => account.id], () => {
  if (account.status !== 'active' || (route.meta.section !== 'catalog' && route.name !== 'library')) return
  pendingTrack.value = undefined
  if (recommendationRoute.value) {
    selectedPlaylist.value = undefined
    query.value = ''
    return
  }
  if (route.name === 'playlist' && typeof route.params.id === 'string') {
    const id = route.params.id
    selectedPlaylist.value = pendingPlaylist?.id === id ? pendingPlaylist
      : playlists.items.value.find(item => item.id === id) ?? { id, title: '', revision: 0, item_count: 0 }
    pendingPlaylist = undefined
    query.value = ''
    return
  }
  selectedPlaylist.value = undefined
  const target = pendingView && router.resolve(catalogLocation(pendingView)).fullPath === route.fullPath
    ? pendingView : readCatalogRoute(route)
  pendingView = undefined
  query.value = target.kind === 'search' ? target.query : ''
  if (target.kind === 'search' && (view.value.kind !== 'search' || view.value.query !== target.query)) searchRevision.value++
  if (target.kind === 'recent') homeRevision.value++
  navigateCatalog(target, isHistoryNavigation())
}, { immediate: true })

function navigateHistory(direction: -1 | 1) {
  router.go(direction)
}

function handleSearchShortcut(event: KeyboardEvent) {
  if (!(event.ctrlKey || event.metaKey) || event.altKey || event.key.toLowerCase() !== 'k') return
  if (!topbar.value) return
  if (event.target instanceof HTMLElement && (event.target.isContentEditable || event.target.matches('input, textarea, select'))) return
  event.preventDefault()
  topbar.value.focusSearch()
}

watch(libraryCompact, (compact) => writePreference(libraryPreference, String(compact)))
onMounted(() => window.addEventListener('keydown', handleSearchShortcut))
onUnmounted(() => window.removeEventListener('keydown', handleSearchShortcut))
</script>

<template>
  <div :class="[$style.workspace, { [$style['with-queue']]: rightPanel !== null && account.status === 'active', [$style['with-player']]: account.status === 'active' }]" :data-library-layout="libraryCompact ? 'compact' : 'expanded'">
    <WorkspaceTopbar
      ref="topbar" v-model="query" :active="account.status === 'active'" :local-player="localPlayer" :section="section" :home-active="route.path === '/'" :library-active="route.path.startsWith('/library/')"
      :can-back="canBack" :can-forward="canForward" :username="account.username" :account-busy="session.busy.value"
      @navigate="$emit('navigate', $event)" @logout="session.logout" @home="openHome" @search="search" @back="navigateHistory(-1)" @forward="navigateHistory(1)"
    />
    <LibraryPanel
      :key="account.id" v-model="libraryCompact"
      :active="account.status === 'active'" :playlists="playlists" :library-revision="libraryRevision" :artist-revision="artistRevision" :album-revision="albumRevision"
      :selected-playlist-id="section === 'catalog' ? selectedPlaylist?.id : undefined" :playlist-artwork="libraryPlaylistArtwork"
      :selected-liked="section === 'catalog' && !selectedPlaylist && view.kind === 'liked'"
      :selected-album-id="section === 'catalog' && !selectedPlaylist && (view.kind === 'release' || (view.kind === 'discovery' && view.scope === 'release')) ? view.id : undefined"
      :selected-artist-id="section === 'catalog' && !selectedPlaylist && (view.kind === 'artist' || (view.kind === 'discovery' && view.scope === 'artist')) ? view.id : undefined"
      @open-artist="openCatalog" @open-album="openCatalog" @open-playlist="openPlaylist" @open-liked-tracks="openLikedTracks()" @open-saved-albums="openLikedTracks('saved_albums')"
    />
    <main ref="mainScroll" :class="$style.main">
      <WorkspaceHeading v-if="!recommendationRoute" ref="workspaceHeading" :section="section" :view="view" :playlist="selectedPlaylist" :title-override="route.name === 'thematic-list' ? t('recommendationThematic') : undefined" :username="account.status === 'active' ? account.username : undefined" :collection-subtitle="collectionSubtitle" :playlist-artwork="playlistArtwork" />
      <p v-if="account.network_reauth_required" role="status" :class="$style['reauth-notice']">
        {{ t('authReauthRequired') }}
        <UiButton variant="ghost" @click="emit('navigate', 'account')">
          {{ t('authAccount') }}
        </UiButton>
      </p>
      <form v-if="pendingTrack && (!cachedPlaylists || cachedCatalog)" id="playlist-add-track" :class="$style['playlist-picker']" @submit.prevent="addToPlaylist">
        <label for="target-playlist">{{ t('playlistAddTrack', { title: pendingTrack.title }) }}</label>
        <select id="target-playlist" v-model="targetPlaylist" :disabled="adding">
          <option v-for="playlist in playlistChoices" :key="playlist.id" :value="playlist.id">
            {{ playlist.title }}
          </option>
        </select>
        <UiButton type="submit" :disabled="adding || !targetPlaylist">
          {{ t('playlistAdd') }}
        </UiButton>
        <UiButton variant="ghost" :disabled="adding" @click="pendingTrack = undefined">
          {{ t('playlistCancel') }}
        </UiButton>
        <p v-if="addError" role="alert">
          {{ t(addError) }}
        </p>
      </form>
      <RecommendationCollectionPage
        v-if="recommendationRoute && account.status === 'active'" :key="route.fullPath"
        :id="recommendationRoute.id" :kind="recommendationRoute.kind" :offline="account.network_reauth_required"
        :source-playback="localPlayer" :busy="player?.busy ?? false" :downloaded="player?.downloadedIds ?? new Set<string>()" :pending="pendingDownloadIds"
        :active-recording="player?.activeRecordingId" :playing="player?.playing" :like-state="likeState"
        @play="(tracks, index, shuffled, context) => player?.playContext(tracks, index, shuffled, context)"
        @open="openCatalog" @download="recording => player?.downloadRecording(recording)" @like="toggleLike"
        @saved="playlist => { openPlaylist(playlist); void playlists.load(true); void updateLibrary().catch(() => undefined) }"
      />
      <PlaylistTracks
        v-else-if="section === 'catalog' && account.status === 'active' && selectedPlaylist"
        :key="selectedPlaylist.id" :playlist-id="selectedPlaylist.id" :library-revision="libraryRevision"
        :update-library="updateLibrary" :remove-playlist="removePlaylist" :source-playback="localPlayer"
        :audio-busy="player?.busy ?? false" :download-busy="player?.downloading ?? false" :active-recording-id="player?.activeRecordingId" :playing="player?.playing"
        :downloaded-ids="player?.downloadedIds" :pending-ids="pendingDownloadIds" :download-items="player?.downloadItems"
        :like-state="likeState" :like-saving="likeSaving"
        @play-context="(tracks, index, shuffled) => player?.playContext(tracks, index, shuffled, collectionListeningContext('playlist', selectedPlaylist?.id))" @download="recording => player?.downloadRecording(recording)"
        @collection-subtitle="collectionSubtitle = $event" @enqueue="enqueue" @toggle-like="toggleLike" @expired="session.loadProfile" @refreshed="refreshPlaylist" @open="openCatalog"
      />
      <template v-else-if="section === 'catalog' && account.status === 'active'">
        <RecommendationHome
          :key="homeRevision" :visible="view.kind === 'recent'" :thematic-only="route.name === 'thematic-list'" :profile="JSON.stringify([session.serverUrl.value, account.id])"
          :username="account.username" :playlist-artwork="libraryPlaylistArtwork"
          :source-playback="localPlayer" :offline="account.network_reauth_required" :busy="player?.busy ?? false"
          :downloaded="player?.downloadedIds ?? new Set<string>()" :active-recording="player?.activeRecordingId" :playing="player?.playing"
          :like-state="likeState" @play="(tracks, index, shuffled, context) => player?.playContext(tracks, index, shuffled, context)"
          @like="toggleLike" @download="recording => player?.downloadRecording(recording)" @open="openView" @radio="startRadio"
          @playlist="openPlaylist" @history="$emit('navigate', $event === 'collections' ? 'history' : 'frequent')"
          @collection="collection => router.push({ name: 'recommendation', params: { kind: collection.kind, id: collection.id } })" @all-themes="router.push({ name: 'thematic-list' })" @all-radio="router.push({ name: 'radio-list' })"
        >
          <template #library>
            <HomePlaylistShelf
              v-if="view.kind === 'recent'" :playlists="playlists" :artwork="libraryPlaylistArtwork"
              @open-playlist="openPlaylist" @open-liked-tracks="openLikedTracks()"
            />
          </template>
        </RecommendationHome>
      </template>
      <LibraryBrowse
        v-else-if="isLibrarySection(section) && account.status === 'active'" :section="section"
        :album-revision="libraryRevision + albumRevision" :artist-revision="libraryRevision + artistRevision"
        @navigate="$emit('navigate', $event)" @open="openCatalog" @liked="openLikedTracks()"
      >
        <template #default="{ query: libraryQuery }">
          <HomePlaylistShelf :playlists="playlists" :query="libraryQuery" :artwork="libraryPlaylistArtwork" manage @open-playlist="openPlaylist" @open-liked-tracks="openLikedTracks()" />
        </template>
      </LibraryBrowse>
      <CollectionHistoryShelf
        v-else-if="(section === 'history' || section === 'frequent') && account.status === 'active'" full
        :view="section === 'history' ? 'collections' : 'frequent'" :profile="JSON.stringify([session.serverUrl.value, account.id])"
        :username="account.username" :playlist-artwork="libraryPlaylistArtwork" :offline="account.network_reauth_required"
        :source-playback="localPlayer" :busy="player?.busy ?? false" :downloaded="player?.downloadedIds ?? new Set<string>()"
        @open="openView" @playlist="openPlaylist" @radio="startRadio" @collection="collection => router.push({ name: 'recommendation', params: { kind: collection.kind, id: collection.id } })" @play="(tracks, index, shuffled, context) => player?.playContext(tracks, index, shuffled, context)"
      />
      <RadioStationsPage v-else-if="route.name === 'radio-list'" :enabled="localPlayer && !account.network_reauth_required" @open="startRadio" />
      <RadioPage
        v-else-if="section === 'radio'" :station="radioStation" :can-next="player?.radioCanNext"
        :requested-title="radioRoute?.title" :can-start="Boolean(radioRoute && localPlayer && !account.network_reauth_required)"
        @start="radioRoute && startRadio(radioRoute.kind, radioRoute.id, radioRoute.title, false)"
        :downloads="player?.downloadItems"
        :playing="player?.playing" :waiting="Boolean(player?.busy || player?.phase)"
        @home="openHome" @next="player?.nextTrack()" @retry="player?.retryRadio()" @play="player?.toggleContextItem($event)"
      />
      <DownloadsPanel
        v-else-if="section === 'downloads' && localPlayer" :audio-busy="player?.busy ?? false"
        :history-profile="JSON.stringify([session.serverUrl.value, account.id])"
        :album-queue="albumRows" :collections="albumDownloads.collectionRows.value" :discard-album="albumDownloads.discard" @retry-album="albumDownloads.retry" @cancel-collection="albumDownloads.cancelCollection"
        :download-busy="player?.downloading ?? false" :active-recording-id="player?.activeRecordingId" :playing="player?.playing" @play="item => player?.openManagedTrack(item)"
        @remove="item => player?.requestRemove({ id: item.recording_id, title: item.title })"
      />
      <div v-else-if="section !== 'catalog'" :class="$style['page-content']">
        <slot />
      </div>
      <CatalogResults
        v-if="account.status === 'active' && (section === 'library' || (section === 'catalog' && !selectedPlaylist && !recommendationRoute && view.kind !== 'recent'))"
        :view="view"
        :items="items"
        :cursor="cursor"
        :cached="cachedCatalog"
        :loading="loading"
        :error="error"
        :like-saving="likeSaving"
        :likes-pending="likesPending"
        :like-error="likeError"
        :playlists="playlistChoices" :can-add-to-playlist="playlistChoices.length > 0 && (!cachedPlaylists || cachedCatalog)"
        :source-playback="localPlayer"
        :audio-busy="player?.busy ?? false" :download-busy="player?.downloading ?? false" :active-recording-id="player?.activeRecordingId" :playing="player?.playing"
        :downloaded-ids="player?.downloadedIds" :pending-ids="pendingDownloadIds" :download-items="player?.downloadItems"
        :search-revision="searchRevision" :library-revision="libraryRevision" :active-track-key="player?.activeTrackKey" :queued-downloads="player?.queuedDownloads"
        :audio-resolving="Boolean(player?.phase)"
        @remove-download="item => player?.requestRemove({ id: item.recording_id, title: item.title })"
        @album-changed="albumChanged" @artist-changed="artistChanged" @collection-subtitle="collectionSubtitle = $event"
        @play-context="(tracks, index, shuffled) => player?.playContext(tracks, index, shuffled, view.kind === 'release' ? collectionListeningContext('album', view.id) : view.kind === 'artist' ? collectionListeningContext('artist', view.id) : view.kind === 'liked' ? collectionListeningContext('liked', account.id) : undefined)" @download="recording => player?.downloadRecording(recording)"
        @published="show(view)"
        @filter="filterResults"
        @open-catalog="openCatalog"
        @more="load"
        @enqueue="enqueue"
        @add-to-playlist="pickPlaylist"
        @toggle-like="toggleLike"
        @radio="startRadio('artist', $event, 'title' in view ? view.title : undefined)"
        @discovery-radio="startRadio('discovery_artist', $event, 'title' in view ? view.title : undefined)"
      />
      <TrackActionDialog
        v-if="trackMenu.target.value" :key="trackMenu.serial.value" :target="trackMenu.target.value" :mode="trackMenu.mode.value"
        :playlists="playlistChoices" :catalog-playlist-available="!cachedPlaylists || cachedCatalog"
        :download-items="player?.downloadItems ?? []" @close="trackMenu.close" @open="trackMenu.navigate"
        :radio-enabled="localPlayer && !account.network_reauth_required"
        @queue="trackMenu.queue" @playlist="trackMenu.playlist" @radio="startTrackRadio"
        @less-like="lessLikeThis"
      />
    </main>
    <PlaybackPanel
      v-if="account.status === 'active'"
      v-show="rightPanel !== null" :mode="rightPanel" :lyrics-query="player?.lyricsQuery" :lyrics-position="player?.lyricsPosition"
      :items="queueItems" :context-items="player?.contextItems ?? []" v-model="queueTab" :recent-items="player?.recentTracks ?? []" :active-track-key="player?.activeTrackKey"
      :save-failed="saveFailed"
      :local-audio="localPlayer"
      :audio-busy="player?.busy" :active-queue-id="player?.activeQueueId" :playing="player?.playing"
      :downloaded-ids="player?.downloadedIds" :pending-ids="pendingDownloadIds" :download-items="player?.downloadItems" :download-busy="player?.downloading"
      @download="recording => player?.downloadRecording(recording)"
      @close="rightPanel = null" @seek="player?.seekLyrics($event)" @offset="player?.setLyricsOffset($event)" @move="queue.move" @play-context="item => player?.toggleContextItem(item)"
      @remove="queue.remove" @play-recent="track => player?.playContext([track], 0)"
      @open-recording="openQueuedRecording" @play-item="id => player?.playQueueItem(id)"
    />
    <div v-if="account.status === 'active' && !localPlayer" :class="$style['queue-fallback']">
      <UiIconButton id="toggle-playback-panel" :label="t('playbackPanel')" :pressed="rightPanel === 'queue'" :aria-expanded="rightPanel === 'queue'" aria-controls="playback-panel" @click="rightPanel = rightPanel === 'queue' ? null : 'queue'">
        <ListMusic :size="19" aria-hidden="true" />
      </UiIconButton>
    </div>
    <LocalPlayer
      v-if="account.status === 'active'" ref="player" :profile="JSON.stringify([session.serverUrl.value, account.id])" :panel="rightPanel" :queue-items="queueItems"
      :like-state="likeState" :like-saving="likeSaving" :like-error="likeError" @toggle-like="toggleLike"
      @toggle-panel="rightPanel = rightPanel === $event ? null : $event" @available="localPlayer = $event"
    />
  </div>
</template>

<style module lang="scss" src="./WorkspacePage.module.scss" />
