<script setup lang="ts">
import type { ContextItem, PlaybackTrack } from '../../../entities/playback-queue'
import type { AccountSession } from '../../../features/account-session'
import type { BackgroundContext } from '../../../shared/background'
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { Account, CatalogDestination, CatalogTrack, DiscoveryDestination, Playlist } from '../../../shared/platform'
import type { RadioLaunchSeed } from '../../../shared/platform/recommendations'
import type { PlaybackSessionView } from '../../../widgets/local-player'
import type { WorkspaceSection } from '../model/section'
import { ListMusic } from '@lucide/vue'
import { computed, nextTick, onMounted, onUnmounted, ref, shallowRef, watch, watchEffect } from 'vue'
import { useI18n } from 'vue-i18n'
import { provideTrackMetadata } from '../../../entities/catalog-entry'
import { provideDiscoveryCredits, providePlaybackLikes, usePlaybackQueue } from '../../../entities/playback-queue'
import { provideAlbumDownloadQueue } from '../../../features/discover-music'
import { CollectionTrackDownload, DownloadsPanel, provideDownloadInventory, usePriorityDownloadRows, useStorageMonochromeChallenge } from '../../../features/manage-downloads'
import { usePlaylists } from '../../../features/manage-playlists'
import { CollectionHistoryShelf, hasActiveRadioView, provideDailyMixArtwork, RadioPage, RadioStationsPage, RecommendationCollectionPage, RecommendationHome, useRadioPreview } from '../../../features/recommendations'
import { canAdminister, collectionListeningContext, usePlatformAdapter } from '../../../shared/platform'
import { notify, UiIconButton, UiMediaPicker, UiModal } from '../../../shared/ui'
import { LibraryPanel } from '../../../widgets/library-panel'
import { LocalPlayer, PlaybackSession } from '../../../widgets/local-player'
import { PlaybackPanel } from '../../../widgets/playback-panel'
import { prepareRadioRecording } from '../model/radioRecording'
import { isLibrarySection } from '../model/section'
import { useCatalog } from '../model/useCatalog'
import { useCatalogEditorNavigation } from '../model/useCatalogEditorNavigation'
import { useWorkspaceLibrary } from '../model/useWorkspaceLibrary'
import { useWorkspaceNavigation } from '../model/useWorkspaceNavigation'
import { useWorkspacePlaylistPicker } from '../model/useWorkspacePlaylistPicker'
import { useWorkspaceTrackMenu } from '../model/useWorkspaceTrackMenu'
import CatalogResults from './CatalogResults.vue'
import HomePlaylistShelf from './HomePlaylistShelf.vue'
import LibraryBrowse from './LibraryBrowse.vue'
import PlaylistTracks from './PlaylistTracks.vue'
import RecommendationDownloadActions from './RecommendationDownloadActions.vue'
import TrackActionDialog from './TrackActionDialog.vue'
import WorkspaceCatalogEditors from './WorkspaceCatalogEditors.vue'
import WorkspaceHeading from './WorkspaceHeading.vue'
import WorkspaceLayout from './WorkspaceLayout.vue'
import WorkspaceManualDownload from './WorkspaceManualDownload.vue'
import WorkspaceReauthNotice from './WorkspaceReauthNotice.vue'
import WorkspaceTopbar from './WorkspaceTopbar.vue'

const { account, session, section, updateLibrary, libraryRevision, monitorStorage } = defineProps<{ account: Account; session: AccountSession; section: WorkspaceSection; updateLibrary: () => Promise<void>; libraryRevision: number; monitorStorage: boolean }>()
const emit = defineEmits<{ navigate: [section: WorkspaceSection, replace?: boolean]; backgroundContext: [context: BackgroundContext] }>()
const documentDesktop = document.documentElement.hasAttribute('data-ambient-desktop')
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const topbar = ref<InstanceType<typeof WorkspaceTopbar>>()
const workspaceHeading = ref<InstanceType<typeof WorkspaceHeading>>()
const { view, items, cursor, cached: cachedCatalog, loading, refreshing, error, load, show, refresh: refreshCatalog, navigate: navigateCatalog, rememberDiscoveryArtwork, likesPending, likeSaving, likeError, likeState, toggleLike, trackLikes } = useCatalog(session.loadProfile, updateLibrary, () => libraryRevision, () => JSON.stringify([session.serverUrl.value, account.id, account.status]))
const rightPanel = ref<'queue' | 'lyrics' | null>(null)
const queueTab = ref<'queue' | 'recent'>('queue')
const localPlayer = ref(false)
const downloadsSupported = ref(false)
const platform = usePlatformAdapter()
const inventory = provideDownloadInventory(() => JSON.stringify([session.serverUrl.value, account.id, account.status]))
let workspaceClosed = false
onMounted(async () => {
  const capabilities = await platform.capabilities().catch(() => undefined)
  if (workspaceClosed || !capabilities?.downloads) return
  downloadsSupported.value = true
  inventory.start()
})
onUnmounted(() => { workspaceClosed = true })
const player = shallowRef<PlaybackSessionView>()
const albumDownloads = provideAlbumDownloadQueue(
  () => JSON.stringify([session.serverUrl.value, account.id, account.status]),
  () => inventory.queuedDownloads.value,
  () => inventory.downloadItems.value,
  () => inventory.transferBusy.value,
  (recording, manual) => player.value?.completeDownload(recording, manual) ?? inventory.complete(recording.id),
)
const albumRows = albumDownloads.rows
useStorageMonochromeChallenge(() => JSON.stringify([session.serverUrl.value, account.id, account.status]),
  () => downloadsSupported.value && account.status === 'active' && !account.network_reauth_required && !inventory.jobsError.value,
  () => downloadsSupported.value && monitorStorage,
  () => inventory.status.value, () => [...inventory.queuedDownloads.value, ...albumRows.value.filter(row => !inventory.queuedDownloads.value.some(item => item.recording_id && item.recording_id === row.recording_id))], inventory.refreshJobs)
const pendingDownloadIds = computed(() => new Set([
  ...inventory.pendingIds.value,
  ...albumRows.value.flatMap(row => row.recording_id && row.phase !== 'retry' ? [row.recording_id] : []),
]))
provideDiscoveryCredits()
providePlaybackLikes({ trackLikes, state: likeState, toggle: toggleLike, saving: () => likeSaving.value, revision: () => libraryRevision })
provideDailyMixArtwork(() => JSON.stringify([session.serverUrl.value, account.id, account.status]))
const metadataStore = provideTrackMetadata(() => JSON.stringify([session.serverUrl.value, account.id]), () => libraryRevision)
const queue = usePlaybackQueue(() => ({ userId: account.id, serverUrl: session.serverUrl.value }), metadataStore)
const { items: queueItems, saveFailed } = queue
const playlists = usePlaylists(() => account.status === 'active', session.loadProfile, updateLibrary, () => JSON.stringify([session.serverUrl.value, account.id]))
const { cached: cachedPlaylists } = playlists
const playlistChoices = computed(() => playlists.items.value.filter((playlist) => !playlist.creation_status))
const {
  router, route, selectedPlaylist, query, searchRevision, mainScroll, recommendationRoute, radioRoute,
  canBack, canForward, homeVisible, openPlaylist, openLikedTracks, search, filterResults,
  openView, openCatalog, openHome, navigateHistory, syncRoutes,
} = useWorkspaceNavigation({
  status: () => account.status, accountId: () => account.id, playlists: () => playlists.items.value,
  refreshPlaylist, view, show, navigateCatalog, player: () => player.value,
})
const collectionSubtitle = ref('')
const collectionArtists = ref<(CatalogDestination | DiscoveryDestination)[]>([])
function updateCollectionSubtitle(subtitle: string, artists: (CatalogDestination | DiscoveryDestination)[] = []) {
  collectionSubtitle.value = subtitle
  collectionArtists.value = artists
}
const {
  libraryCompact, artistRevision, albumRevision, playlistSnapshots, discoverySnapshots,
  libraryPlaylistArtwork, playlistArtwork, playlistBackground, albumChanged, artistChanged,
} = useWorkspaceLibrary({
  profile: () => JSON.stringify([session.serverUrl.value, account.id, account.status]),
  artworkProfile: () => JSON.stringify([session.serverUrl.value, account.id]),
  selectedPlaylist: () => selectedPlaylist.value,
  playlists: () => playlists.items.value,
  updateLibrary,
})
watchEffect(() => emit('backgroundContext', {
  ...(section === 'catalog' && selectedPlaylist.value ? playlistBackground.value : { collectionArtwork: section === 'catalog' && (view.value.kind === 'release' || (view.value.kind === 'discovery' && view.value.scope === 'release')) ? workspaceHeading.value?.displayedArtwork : undefined }),
  trackArtwork: player.value?.presentation.controller.artwork.value,
  isPlaying: player.value?.playing,
  trackDownloaded: Boolean(player.value?.activeRecordingId && inventory.downloadedIds.value.has(player.value.activeRecordingId)),
}))
watch([() => selectedPlaylist.value?.id, () => view.value.kind, () => 'id' in view.value ? view.value.id : undefined], () => {
  updateCollectionSubtitle('')
}, { immediate: true, flush: 'sync' })
const radioPreview = useRadioPreview()
const previewForRoute = computed(() => {
  const preview = radioPreview.view.value
  return route.name === 'radio-preparing' || (radioRoute.value && radioRoute.value.kind === preview?.seedKind && radioRoute.value.id === preview.seedId) ? preview : undefined
})
const playingStation = computed(() => !radioRoute.value || (player.value?.radioView.seedKind === radioRoute.value.kind && player.value.radioView.seedId === radioRoute.value.id) ? player.value?.radioView : undefined)
const radioStation = computed(() => route.name === 'radio-preparing' ? previewForRoute.value : playingStation.value ?? previewForRoute.value)
const previewVisible = computed(() => !!previewForRoute.value && radioStation.value === previewForRoute.value)
watch([() => route.name, () => radioPreview.view.value?.seedId], ([name, id]) => {
  if (name === 'radio-preparing' && id) {
    void router.replace({ name: 'radio-seed', params: { kind: 'recording', id }, query: { title: radioPreview.view.value?.title } })
  }
})
const playlistPickerModal = ref<InstanceType<typeof UiModal>>()
const playlistCards = computed(() => playlistChoices.value.map(playlist => ({
  id: playlist.id,
  title: playlist.title,
  subtitle: t('playlistItemCount', { count: playlist.item_count }),
  artwork: libraryPlaylistArtwork(playlist.id),
})))
const { pendingTrack, targetPlaylist, adding, addError, pickPlaylist, closePlaylistPicker, addToPlaylist } = useWorkspacePlaylistPicker({
  choices: () => playlistChoices.value,
  cachedPlaylists: () => cachedPlaylists.value,
  cachedCatalog: () => cachedCatalog.value,
  update: playlists.update,
  open: openPlaylist,
  onExpired: () => { void session.loadProfile() },
})
let loadedRevision = 0

watch([() => libraryRevision, playlists.loading], ([revision, busy]) => {
  if (busy || loadedRevision === revision) return
  loadedRevision = revision
  void playlists.load(true)
  if (!selectedPlaylist.value && view.value.kind === 'liked' && !loading.value) void refreshCatalog()
})

function openSavedPlaylist(playlist: Playlist) {
  playlists.rememberSaved(playlist)
  openPlaylist(playlist)
}
function refreshPlaylist(playlist: Playlist) {
  playlists.update(playlist)
  if (selectedPlaylist.value?.id === playlist.id) selectedPlaylist.value = playlist
}

async function removePlaylist(playlist: Playlist, operationId: string, cached: boolean) {
  if (!await playlists.remove(playlist, operationId, cached)) return
  playlistSnapshots.value.delete(playlist.id)
  if (selectedPlaylist.value?.id !== playlist.id) return
  selectedPlaylist.value = undefined
  if (section !== 'catalog') return
  await router.replace({ name: 'catalog' })
  await nextTick()
  workspaceHeading.value?.focus()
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
  closePlaylistPicker()
  if (navigate) void router.push({ name: 'radio-seed', params: { kind, id }, query: { title } })
  if (navigate) void radioPreview.open(kind, id, title)
  else void player.value.startRadio(kind, id, title)
  if (navigate) void nextTick(() => mainScroll.value?.querySelector<HTMLElement>('#workspace-heading')?.focus({ preventScroll: true }))
}

function startWave(navigate = true) {
  if (!localPlayer.value || !player.value || account.network_reauth_required) return
  rightPanel.value = null
  closePlaylistPicker()
  if (navigate) void router.push({ name: 'wave' })
  void player.value.startWave(t('recommendationWave'))
  if (navigate) void nextTick(() => mainScroll.value?.querySelector<HTMLElement>('#workspace-heading')?.focus({ preventScroll: true }))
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

const manualDownloadEnabled = computed(() => canAdminister(account)
  && localPlayer.value && !account.network_reauth_required)
const catalogEditor = useCatalogEditorNavigation(router, route, view, refreshCatalog, () => notify.success(t('recordingEditor.saved')), () => JSON.stringify([session.serverUrl.value, account.id]))
const manualTrack = shallowRef<Exclude<PlaybackTrack, { kind: 'external' }>>()
watch([manualDownloadEnabled, () => account.id, () => session.serverUrl.value, () => route.fullPath], () => { manualTrack.value = undefined }, { flush: 'sync' })
function canManualDownload(track: PlaybackTrack) {
  if (!manualDownloadEnabled.value || track.kind === 'external') return false
  return albumDownloads.canChooseManualSource(track.kind === 'catalog'
    ? { kind: 'catalog', track: track.recording, album: track.album }
    : { kind: 'discovery', track: track.track }) && (track.kind !== 'catalog' || !pendingDownloadIds.value.has(track.recording.id))
}
function openManualDownload(track: PlaybackTrack) {
  if (track.kind === 'external' || !canManualDownload(track)) return
  trackMenu.close()
  manualTrack.value = track
}

function startTrackRadio(seed: string | PlaybackTrack) {
  const title = trackMenu.target.value?.title
  trackMenu.close()
  if (typeof seed === 'string' || seed.kind === 'catalog') {
    startRadio('recording', typeof seed === 'string' ? seed : seed.recording.id, title)
    return
  }
  if (!localPlayer.value || !player.value) return
  rightPanel.value = null
  closePlaylistPicker()
  void router.push({ name: 'radio-preparing', query: { title } })
  void radioPreview.open('recording', '', title, prepareRadioRecording(seed))
  void nextTick(() => mainScroll.value?.querySelector<HTMLElement>('#workspace-heading')?.focus({ preventScroll: true }))
}

function playRadioSnapshot(shuffled: boolean, offline: boolean, item?: ContextItem) {
  if (!player.value || player.value.busy) return
  const available = offline ? inventory.downloadedIds.value : undefined
  if (!previewVisible.value) {
    if (item) void player.value.toggleContextItem(item)
    else void player.value.replayRadio(shuffled, available)
    return
  }
  const { kind, id, title } = radioRoute.value ?? {}
  const batch = radioPreview.batch.value
  const index = item ? previewForRoute.value?.snapshot?.rows.findIndex(row => row.id === item.id) : undefined
  if (kind && id && batch && index !== -1) void player.value.startRadio(kind, id, title, undefined, undefined, { batch, index, shuffled, available })
}

function retryRadio() {
  if (previewVisible.value) radioPreview.retry()
  else player.value?.retryRadio()
}

syncRoutes(closePlaylistPicker)

function setMainScroll(element?: HTMLElement) {
  mainScroll.value = element
}

function handleSearchShortcut(event: KeyboardEvent) {
  if (document.querySelector('dialog[open]')) return
  if (!(event.ctrlKey || event.metaKey) || event.altKey || event.key.toLowerCase() !== 'k') return
  if (!topbar.value) return
  if (event.target instanceof HTMLElement && (event.target.isContentEditable || event.target.matches('input, textarea, select'))) return
  event.preventDefault()
  topbar.value.focusSearch()
}

onMounted(() => window.addEventListener('keydown', handleSearchShortcut))
onUnmounted(() => window.removeEventListener('keydown', handleSearchShortcut))
</script>

<template>
  <PlaybackSession
    v-if="account.status === 'active'" :key="JSON.stringify([session.serverUrl.value, account.id])"
    :profile="JSON.stringify([session.serverUrl.value, account.id])" :queue-items="queueItems" :library-revision="libraryRevision"
    @available="localPlayer = $event" @model="player = $event"
  />
  <WorkspaceLayout :data-workspace-section="section" :data-recommendation-layout="documentDesktop && (section === 'radio' && route.name !== 'wave' || recommendationRoute?.kind === 'daily_mix') ? 'ambient' : undefined" :compact="libraryCompact" :split="section === 'downloads' || route.path === '/' || (section === 'radio' && route.name !== 'wave' && documentDesktop) || (recommendationRoute?.kind === 'daily_mix' && documentDesktop) || (section === 'catalog' && (Boolean(selectedPlaylist) || view.kind === 'artist' || view.kind === 'release' || view.kind === 'discovery' || view.kind === 'liked'))" :centered="section === 'settings'" :with-queue="rightPanel !== null && account.status === 'active'" :with-player="account.status === 'active'" :set-main="setMainScroll">
    <template #topbar>
      <WorkspaceTopbar
        ref="topbar" v-model="query" :active="account.status === 'active'" :downloads-supported="downloadsSupported" :section="section" :home-active="route.path === '/'" :library-active="route.path.startsWith('/library/')"
        :can-back="canBack" :can-forward="canForward" :username="account.username" :account-busy="session.busy.value"
        @navigate="$emit('navigate', $event)" @logout="session.logout" @home="openHome" @search="search" @back="navigateHistory(-1)" @forward="navigateHistory(1)"
      />
    </template>
    <template #library>
      <LibraryPanel
        :key="account.id" v-model="libraryCompact"
        :active="account.status === 'active'" :playlists="playlists" :library-revision="libraryRevision" :artist-revision="artistRevision" :album-revision="albumRevision"
        :selected-playlist-id="section === 'catalog' ? selectedPlaylist?.id : undefined" :playlist-artwork="libraryPlaylistArtwork"
        :selected-liked="section === 'catalog' && !selectedPlaylist && view.kind === 'liked'"
        :selected-album-id="section === 'catalog' && !selectedPlaylist && (view.kind === 'release' || (view.kind === 'discovery' && view.scope === 'release')) ? view.id : undefined"
        :selected-artist-id="section === 'catalog' && !selectedPlaylist
          ? view.kind === 'artist' || (view.kind === 'discovery' && view.scope === 'artist') ? view.id
            : undefined : undefined"
        @open-artist="openCatalog" @open-album="openCatalog" @open-playlist="openPlaylist" @open-liked-tracks="openLikedTracks()"
      />
    </template>
    <WorkspaceHeading v-if="!recommendationRoute && section !== 'radio' && section !== 'catalog-editor'" ref="workspaceHeading" :hide-heading="route.path === '/' || section === 'downloads' && downloadsSupported" :section="section" :view="view" :playlist="selectedPlaylist" :title-override="route.name === 'thematic-list' ? t('recommendationThematic') : undefined" :username="account.status === 'active' ? account.username : undefined" :collection-subtitle="collectionSubtitle" :collection-artists="collectionArtists" :playlist-artwork="playlistArtwork" :edit-artwork="manualDownloadEnabled" :artist-revision="artistRevision" :artwork-profile="`${session.serverUrl.value}:${account.id}`" :artwork-offline="account.network_reauth_required" @open-artist="openCatalog" />
    <WorkspaceReauthNotice v-if="account.network_reauth_required" @open-account="emit('navigate', 'account')" />
    <UiModal ref="playlistPickerModal" :open="Boolean(pendingTrack && (!cachedPlaylists || cachedCatalog))" :dismissible="!adding" size="wide" :aria-label="t('trackAddPlaylist')" @close="closePlaylistPicker">
      <UiMediaPicker
        v-if="pendingTrack" id="playlist-add-track" v-model="targetPlaylist"
        :title="t('playlistAddTrack', { title: pendingTrack.title })" :items="playlistCards"
        :submit-label="t('playlistAdd')" :cancel-label="t('playlistCancel')" :empty-label="t('playlistPickerEmpty')"
        :busy="adding" :error="addError ? t(addError) : undefined"
        @submit="addToPlaylist" @cancel="playlistPickerModal?.dismiss()"
      />
    </UiModal>
    <KeepAlive v-if="account.status === 'active'" :key="JSON.stringify([session.serverUrl.value, account.id])">
      <RecommendationHome
        v-if="homeVisible" :visible="true" :thematic-only="route.name === 'thematic-list'" :profile="JSON.stringify([session.serverUrl.value, account.id])"
        :username="account.username" :playlist-artwork="libraryPlaylistArtwork"
        :source-playback="localPlayer" :offline="account.network_reauth_required" :busy="player?.busy ?? false"
        :downloaded="inventory.downloadedIds.value" :active-recording="player?.activeRecordingId" :playing="player?.playing"
        :like-state="likeState" @play="(tracks, index, shuffled, context) => player?.playContext(tracks, index, shuffled, context)"
        @like="toggleLike" @download="recording => player?.downloadRecording(recording)" @open="openView" @radio="startRadio" @wave="startWave()"
        @playlist="openPlaylist" @history="$emit('navigate', $event === 'collections' ? 'history' : 'frequent')"
        @daily="id => router.push(account.network_reauth_required
          ? { name: 'recommendation', params: { kind: 'daily_mix', id } }
          : { name: 'daily-current' })"
        @collection="collection => router.push({ name: 'recommendation', params: { kind: collection.kind, id: collection.id } })" @all-radio="router.push({ name: 'radio-list' })"
      >
        <template #library>
          <HomePlaylistShelf
            :playlists="playlists" :artwork="libraryPlaylistArtwork"
            @open-playlist="openPlaylist" @open-liked-tracks="openLikedTracks()"
          />
        </template>
      </RecommendationHome>
    </KeepAlive>
    <RecommendationCollectionPage
      v-if="recommendationRoute && account.status === 'active'" :id="recommendationRoute.id"
      :key="route.fullPath" :kind="recommendationRoute.kind" :offline="account.network_reauth_required"
      :source-playback="localPlayer" :busy="player?.busy ?? false" :downloaded="inventory.downloadedIds.value" :pending="pendingDownloadIds" :prioritize-downloads="usePriorityDownloadRows"
      :active-recording="player?.activeRecordingId" :playing="player?.playing" :like-state="likeState"
      @play="(tracks, index, shuffled, context) => player?.playContext(tracks, index, shuffled, context)"
      @open="openCatalog" @like="toggleLike"
      @saved="openSavedPlaylist"
    >
      <template #collection-download="{ title, tracks, count, offline }">
        <RecommendationDownloadActions :snapshot-id="recommendationRoute.id" :title="title" :tracks="tracks" :count="count" :offline="offline" />
      </template>
      <template #track-download="{ track, state }">
        <CollectionTrackDownload :title="track.title" :recording-id="track.id" :state="state" @download="player?.downloadRecording(track)" />
      </template>
    </RecommendationCollectionPage>
    <PlaylistTracks
      v-else-if="section === 'catalog' && account.status === 'active' && selectedPlaylist"
      :key="JSON.stringify([session.serverUrl.value, account.id, account.status, selectedPlaylist.id])" :playlist-id="selectedPlaylist.id" :snapshot-cache="playlistSnapshots" :library-revision="libraryRevision"
      :playlist-revision="playlists.items.value.find(item => item.id === selectedPlaylist?.id)?.revision ?? selectedPlaylist.revision"
      :update-library="updateLibrary" :remove-playlist="removePlaylist" :source-playback="localPlayer"
      :audio-busy="player?.busy ?? false" :download-busy="player?.downloading ?? false" :active-recording-id="player?.activeRecordingId" :playing="player?.playing"
      :downloaded-ids="inventory.downloadedIds.value" :pending-ids="pendingDownloadIds" :download-items="inventory.downloadItems.value"
      :like-state="likeState" :like-saving="likeSaving"
      @play-context="(tracks, index, shuffled) => player?.playContext(tracks, index, shuffled, collectionListeningContext('playlist', selectedPlaylist?.id))" @download="recording => player?.downloadRecording(recording)"
      @collection-subtitle="collectionSubtitle = $event" @toggle-like="toggleLike" @expired="session.loadProfile" @refreshed="refreshPlaylist" @open="openCatalog"
    />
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
      :source-playback="localPlayer" :busy="player?.busy ?? false" :downloaded="inventory.downloadedIds.value"
      @open="openView" @playlist="openPlaylist" @radio="startRadio" @collection="collection => router.push({ name: 'recommendation', params: { kind: collection.kind, id: collection.id } })" @play="(tracks, index, shuffled, context) => player?.playContext(tracks, index, shuffled, context)"
    />
    <RadioStationsPage v-else-if="route.name === 'radio-list' || (route.name === 'radio' && (!hasActiveRadioView(radioStation) || radioStation?.seedKind === 'wave'))" :key="String(route.name)" :home-only="route.name === 'radio'" :enabled="localPlayer && !account.network_reauth_required" :offline-enabled="localPlayer" @open="startRadio" />
    <RadioPage
      v-else-if="section === 'radio'" :station="route.name === 'wave' ? (radioStation?.seedKind === 'wave' ? radioStation : undefined) : radioStation" :wave="route.name === 'wave'"
      :requested-title="route.name === 'wave' ? t('recommendationWave') : radioRoute?.title ?? (route.name === 'radio-preparing' && typeof route.query.title === 'string' ? route.query.title : undefined)" :can-start="(route.name === 'wave' && localPlayer && !account.network_reauth_required) || Boolean(radioRoute && localPlayer && (!account.network_reauth_required || radioRoute.kind !== 'discovery_artist'))"
      :downloads="inventory.downloadItems.value" :downloaded="inventory.downloadedIds.value" :pending="pendingDownloadIds"
      :prioritize-downloads="usePriorityDownloadRows"
      :profile="JSON.stringify([session.serverUrl.value, account.id])" :offline="account.network_reauth_required"
      :playing="player?.playing"
      :waiting="Boolean(player?.busy || player?.phase)" @start="route.name === 'wave' ? startWave(false) : radioRoute && startRadio(radioRoute.kind, radioRoute.id, radioRoute.title)"
      @home="openHome" @stations="router.push({ name: 'radio-list' })" @retry="retryRadio" @play="playRadioSnapshot(false, Boolean(account.network_reauth_required || radioStation?.snapshot?.cached), $event)"
      @replay="playRadioSnapshot"
      @saved="openSavedPlaylist"
    >
      <template v-if="downloadsSupported" #collection-download="{ id, title, tracks, count, offline }">
        <RecommendationDownloadActions :snapshot-id="id" :title="title" :tracks="tracks" :count="count" :offline="offline" />
      </template>
      <template #track-download="{ track, state }">
        <CollectionTrackDownload :title="track.title" :recording-id="track.id" :state="downloadsSupported ? state : undefined" @download="player?.downloadRecording(track)" />
      </template>
    </RadioPage>
    <DownloadsPanel
      v-else-if="section === 'downloads' && downloadsSupported" :audio-busy="!localPlayer || (player?.busy ?? false)"
      :history-profile="JSON.stringify([session.serverUrl.value, account.id])"
      :album-queue="albumRows" :collections="albumDownloads.collectionRows.value" :discard-album="albumDownloads.discard" :can-retry-youtube="albumDownloads.canRetryYoutube" :retry-youtube="albumDownloads.retryYoutube" :download-busy="player?.downloading ?? false" :active-recording-id="player?.activeRecordingId"
      :playing="player?.playing" @retry-album="albumDownloads.retry" @cancel-collection="albumDownloads.cancelCollection" @play="item => player?.openManagedTrack(item)"
      @remove="item => player?.requestRemove({ id: item.recording_id, title: item.title })"
    />
    <div v-else-if="section !== 'catalog'" v-show="section !== 'catalog-editor'" :class="[$style['page-content'], { [$style['wide-content']]: section === 'source-settings' }]">
      <slot />
    </div>
    <WorkspaceCatalogEditors v-if="section === 'catalog-editor' && manualDownloadEnabled" @artist-changed="artistChanged" />
    <CatalogResults
      v-if="account.status === 'active' && (section === 'library' || (section === 'catalog' && !selectedPlaylist && !recommendationRoute && view.kind !== 'recent'))"
      :view="view"
      :discovery-snapshots="discoverySnapshots"
      :items="items"
      :cursor="cursor"
      :cached="cachedCatalog"
      :loading="loading"
      :refreshing="refreshing"
      :error="error"
      :like-saving="likeSaving" :like-state="likeState"
      :likes-pending="likesPending"
      :like-error="likeError"
      :playlists="playlistChoices" :can-add-to-playlist="playlistChoices.length > 0 && (!cachedPlaylists || cachedCatalog)"
      :source-playback="localPlayer"
      :audio-busy="player?.busy ?? false" :download-busy="player?.downloading ?? false" :active-recording-id="player?.activeRecordingId" :playing="player?.playing"
      :downloaded-ids="inventory.downloadedIds.value" :pending-ids="pendingDownloadIds" :download-items="inventory.downloadItems.value"
      :search-revision="searchRevision" :library-revision="libraryRevision" :active-track-key="player?.activeTrackKey" :queued-downloads="inventory.queuedDownloads.value"
      :audio-resolving="Boolean(player?.phase)" :can-edit-artwork="workspaceHeading?.canEditArtwork" :release-visibility-profile="account.status === 'active' && !account.network_reauth_required ? JSON.stringify([session.serverUrl.value, account.id]) : undefined" :can-merge-artist-releases="canAdminister(account) && !account.network_reauth_required"
      @remove-download="item => player?.requestRemove({ id: item.recording_id, title: item.title })"
      @album-changed="albumChanged" @artist-changed="artistChanged" @collection-subtitle="updateCollectionSubtitle" @collection-artwork="rememberDiscoveryArtwork"
      @play-context="(tracks, index, shuffled) => player?.playContext(tracks, index, shuffled, view.kind === 'release' ? collectionListeningContext('album', view.id) : view.kind === 'artist' ? collectionListeningContext('artist', view.id) : view.kind === 'liked' ? collectionListeningContext('liked', account.id) : undefined)"
      @download="recording => player?.downloadRecording(recording)"
      @published="show(view)"
      @filter="filterResults"
      @open-catalog="openCatalog"
      @more="load" @enqueue="enqueue"
      @add-to-playlist="pickPlaylist"
      @toggle-like="toggleLike"
      @radio="startRadio('artist', $event, 'title' in view ? view.title : undefined)" @edit-artwork="workspaceHeading?.openArtworkEditor()" @edit-artist="workspaceHeading?.openArtistEditor()" @edit-album="workspaceHeading?.openAlbumEditor()" @create-recording="catalogEditor.create()"
      @discovery-radio="startRadio('discovery_artist', $event, 'title' in view ? view.title : undefined)"
    />
    <TrackActionDialog
      v-if="trackMenu.target.value" :key="`${account.id}:${trackMenu.serial.value}`" :target="trackMenu.target.value" :mode="trackMenu.mode.value"
      :playlists="playlistCards" :catalog-playlist-available="!cachedPlaylists || cachedCatalog"
      :download-items="inventory.downloadItems.value" :radio-enabled="localPlayer && !account.network_reauth_required" :feedback-enabled="account.status === 'active' && !account.network_reauth_required" :can-manual-download="canManualDownload" :can-edit-recording="manualDownloadEnabled && section !== 'catalog-editor'"
      @close="trackMenu.close"
      @open="trackMenu.navigate" @queue="trackMenu.queue" @playlist="trackMenu.playlist"
      @radio="startTrackRadio" @manual-download="openManualDownload"
      @edit-recording="trackMenu.close(); catalogEditor.edit($event)"
    />
    <WorkspaceManualDownload v-if="manualDownloadEnabled && manualTrack" :track="manualTrack" :allowed="manualDownloadEnabled" @close="manualTrack = undefined" />
    <template #queue>
      <PlaybackPanel
        v-if="account.status === 'active' && !(player?.expanded && rightPanel === 'lyrics')"
        v-show="rightPanel !== null" v-model="queueTab" :mode="rightPanel"
        :lyrics-workspace="player?.lyricsWorkspace" :lyrics-track="{ title: player?.presentation.controller.snapshot.value?.title, artist: player?.presentation.controller.artistLabel.value, artwork: player?.presentation.controller.artwork.value }" :items="player?.displayedManual ?? queueItems" :context-items="player?.displayedContext ?? []" :recent-items="player?.recentTracks ?? []" :active-track-key="player?.activeTrackKey"
        :save-failed="saveFailed"
        :local-audio="localPlayer"
        :audio-busy="player?.busy" :active-queue-id="player?.activeQueueId" :playing="player?.playing"
        :downloaded-ids="inventory.downloadedIds.value" :pending-ids="pendingDownloadIds" :download-items="inventory.downloadItems.value" :download-busy="player?.downloading"
        :like-state="likeState" :like-saving="likeSaving" @like="toggleLike"
        @download="recording => player?.downloadRecording(recording)"
        @close="rightPanel = null" @seek="player?.seekLyrics($event)" @move="(id, direction) => { if (!player?.moveShuffledManual(id, direction)) queue.move(id, direction) }" @play-context="item => player?.toggleContextItem(item)"
        @remove="queue.remove" @play-recent="track => player?.playContext([track], 0)"
        @open-recording="openQueuedRecording" @play-item="id => player?.playQueueItem(id)"
      />
      <div v-if="account.status === 'active' && !localPlayer" :class="$style['queue-fallback']">
        <UiIconButton id="toggle-playback-panel" :label="t('playbackPanel')" :pressed="rightPanel === 'queue'" :aria-expanded="rightPanel === 'queue'" aria-controls="playback-panel" @click="rightPanel = rightPanel === 'queue' ? null : 'queue'">
          <ListMusic :size="19" aria-hidden="true" />
        </UiIconButton>
      </div>
    </template>
    <template #player>
      <LocalPlayer
        v-if="player && account.status === 'active'" v-model:expanded="player.expanded"
        :controller="player.presentation.controller" :downloads="player.presentation.downloads" :panel="rightPanel"
        :like-state="likeState" :like-saving="likeSaving" :like-error="likeError"
        @toggle-like="toggleLike" @toggle-panel="rightPanel = rightPanel === $event ? null : $event"
      />
    </template>
  </WorkspaceLayout>
</template>

<style module lang="scss" src="./WorkspacePage.module.scss" />
