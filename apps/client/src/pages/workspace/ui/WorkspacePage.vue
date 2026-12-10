<script setup lang="ts">
import type { AccountSession } from '../../../features/account-session'
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { Account, CatalogDestination, CatalogFilter, CatalogTrack, DiscoveryDestination, Playlist } from '../../../shared/platform'
import type { WorkspaceSection } from '../model/section'
import { ListMusic } from '@lucide/vue'
import { computed, nextTick, onMounted, onUnmounted, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { usePlaybackQueue } from '../../../entities/playback-queue'
import { DownloadsPanel } from '../../../features/manage-downloads'
import { usePlaylists } from '../../../features/manage-playlists'
import { insertPlaylistTrack, readPlaylistItems, requiresProfileRefresh } from '../../../shared/platform'
import { readPreference, writePreference } from '../../../shared/preferences'
import { UiButton, UiIconButton } from '../../../shared/ui'
import { LibraryPanel } from '../../../widgets/library-panel'
import { LocalPlayer } from '../../../widgets/local-player'
import { PlaybackPanel } from '../../../widgets/playback-panel'
import { useCatalog } from '../model/useCatalog'
import { useWorkspaceHistory } from '../model/useWorkspaceHistory'
import CatalogResults from './CatalogResults.vue'
import HomePlaylistShelf from './HomePlaylistShelf.vue'
import PlaylistTracks from './PlaylistTracks.vue'
import WorkspaceHeading from './WorkspaceHeading.vue'
import WorkspaceTopbar from './WorkspaceTopbar.vue'

const { account, session, section, updateLibrary, libraryRevision } = defineProps<{ account: Account; session: AccountSession; section: WorkspaceSection; updateLibrary: () => Promise<void>; libraryRevision: number }>()
const emit = defineEmits<{ navigate: [section: WorkspaceSection, replace?: boolean] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const topbar = ref<InstanceType<typeof WorkspaceTopbar>>()
const workspaceHeading = ref<InstanceType<typeof WorkspaceHeading>>()
const query = ref('')
const searchRevision = ref(0)
const { view, items, cursor, cached: cachedCatalog, loading, error, load, show, likesPending, likeSaving, likeError, likeState, toggleLike } = useCatalog(session.loadProfile, updateLibrary)
const queueOpen = ref(false)
const queueTab = ref<'queue' | 'recent'>('queue')
const localPlayer = ref(false)
const player = ref<InstanceType<typeof LocalPlayer>>()
const libraryPreference = 'meowwave.library-compact'
const libraryCompact = ref(readPreference(libraryPreference) === 'true')
const queue = usePlaybackQueue(() => ({ userId: account.id, serverUrl: session.serverUrl.value }))
const { items: queueItems, saveFailed } = queue
const playlists = usePlaylists(() => account.status === 'active', session.loadProfile, updateLibrary)
const { cached: cachedPlaylists } = playlists
const playlistChoices = computed(() => playlists.items.value.filter((playlist) => !playlist.creation_status))
const selectedPlaylist = ref<Playlist>()
const collectionSubtitle = ref('')
const playlistArtwork = ref<string | null>(null)
const coverKey = computed(() => selectedPlaylist.value ? `meowwave.playlist-cover:${session.serverUrl.value}:${account.id}:${selectedPlaylist.value.id}` : undefined)
watch([coverKey, () => view.value.kind, () => 'id' in view.value ? view.value.id : undefined], () => {
  collectionSubtitle.value = ''
  playlistArtwork.value = coverKey.value ? readPreference(coverKey.value) : null
}, { immediate: true, flush: 'sync' })
function savePlaylistCover(cover: string) {
  if (!coverKey.value || !writePreference(coverKey.value, cover)) return false
  playlistArtwork.value = cover || null
  return true
}
const navigation = useWorkspaceHistory()
const { canBack, canForward } = navigation
let restoringLocation = false
const pendingTrack = ref<CatalogTrack>()
const targetPlaylist = ref('')
const adding = ref(false)
const addError = ref<keyof Messages>()
let pendingInsert: { playlist: Playlist; trackId: string; itemId: string; operationId: string; cached: boolean } | undefined
let loadedRevision = 0

watch([() => libraryRevision, playlists.loading], ([revision, busy]) => {
  if (busy || loadedRevision === revision) return
  loadedRevision = revision
  void playlists.load(true)
  if (!selectedPlaylist.value && ['liked', 'saved_albums'].includes(view.value.kind) && !loading.value) show(view.value)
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
  await nextTick()
  workspaceHeading.value?.focus()
}

function openPlaylist(playlist: Playlist) {
  selectedPlaylist.value = playlist
  pendingTrack.value = undefined
  emit('navigate', 'catalog')
}

async function openLikedTracks(kind: 'liked' | 'saved_albums' = 'liked') {
  selectedPlaylist.value = undefined
  pendingTrack.value = undefined
  query.value = ''
  show({ kind })
  emit('navigate', 'catalog')
  await nextTick()
  workspaceHeading.value?.focus()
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
  queueOpen.value = true
  queueTab.value = 'queue'
}

function search() {
  const term = query.value.trim()
  if (!term) {
    openHome()
    return
  }
  searchRevision.value++
  selectedPlaylist.value = undefined
  pendingTrack.value = undefined
  show({ kind: 'search', query: term })
  emit('navigate', 'catalog')
}

function searchAlternatives(recording: CatalogTrack) {
  const version = ['live', 'remix', 'acoustic'].includes(recording.version_kind) ? recording.version_kind : ''
  query.value = Array.from([...recording.artists.map(artist => artist.name), recording.title, version].filter(Boolean).join(' ')).slice(0, 200).join('')
  search()
}

function filterResults(filter?: CatalogFilter) {
  if (view.value.kind === 'search' && filter !== view.value.filter) {
    show({ kind: 'search', query: view.value.query, ...(filter ? { filter } : {}) })
  }
}

function openCatalog(destination: CatalogDestination | DiscoveryDestination) {
  selectedPlaylist.value = undefined
  pendingTrack.value = undefined
  show(destination)
  emit('navigate', 'catalog')
  void nextTick(() => workspaceHeading.value?.focus())
}

function home() {
  selectedPlaylist.value = undefined
  pendingTrack.value = undefined
  query.value = ''
  show({ kind: 'recent' })
}

function openHome() {
  home()
  emit('navigate', 'catalog')
}

watch([() => section, view, () => selectedPlaylist.value?.id, () => account.status], () => {
  if (restoringLocation || account.status !== 'active') return
  navigation.record({ section, view: { ...view.value }, playlist: selectedPlaylist.value })
}, { flush: 'post', immediate: true })

watch(() => account.id, () => navigation.reset())

async function navigateHistory(direction: -1 | 1) {
  const target = navigation.go(direction)
  if (!target) return
  restoringLocation = true
  pendingTrack.value = undefined
  selectedPlaylist.value = target.playlist && (playlists.items.value.find(item => item.id === target.playlist?.id) ?? target.playlist)
  query.value = target.view.kind === 'search' ? target.view.query : ''
  if (JSON.stringify(view.value) !== JSON.stringify(target.view)) {
    if (target.view.kind === 'search') searchRevision.value++
    show(target.view)
  }
  emit('navigate', target.section, true)
  await nextTick()
  restoringLocation = false
  workspaceHeading.value?.focus()
}

function handleSearchShortcut(event: KeyboardEvent) {
  if (!(event.ctrlKey || event.metaKey) || event.altKey || event.key.toLowerCase() !== 'k') return
  if (!topbar.value) return
  if (event.target instanceof HTMLElement && (event.target.isContentEditable || event.target.matches('input, textarea, select'))) return
  event.preventDefault()
  topbar.value.focusSearch()
}

watch(() => account.status, (status) => {
  if (status === 'active') home()
}, { immediate: true })
watch(libraryCompact, (compact) => writePreference(libraryPreference, String(compact)))
onMounted(() => window.addEventListener('keydown', handleSearchShortcut))
onUnmounted(() => window.removeEventListener('keydown', handleSearchShortcut))
</script>

<template>
  <div :class="[$style.workspace, { [$style['with-queue']]: queueOpen && account.status === 'active', [$style['with-player']]: account.status === 'active' }]" :data-library-layout="libraryCompact ? 'compact' : 'expanded'">
    <WorkspaceTopbar
      ref="topbar" v-model="query" :active="account.status === 'active'" :local-player="localPlayer" :section="section"
      :can-back="canBack" :can-forward="canForward" :username="account.username" :account-busy="session.busy.value"
      @navigate="$emit('navigate', $event)" @logout="session.logout" @home="openHome" @search="search" @back="navigateHistory(-1)" @forward="navigateHistory(1)"
    />
    <LibraryPanel
      :key="account.id" v-model="libraryCompact"
      :active="account.status === 'active'" :playlists="playlists" :library-revision="libraryRevision"
      :selected-playlist-id="section === 'catalog' ? selectedPlaylist?.id : undefined"
      :selected-album-id="section === 'catalog' && !selectedPlaylist && view.kind === 'release' ? view.id : undefined"
      @open-album="openCatalog" @open-playlist="openPlaylist" @open-liked-tracks="openLikedTracks()" @open-saved-albums="openLikedTracks('saved_albums')"
    />
    <main :class="$style.main">
      <WorkspaceHeading ref="workspaceHeading" :section="section" :view="view" :playlist="selectedPlaylist" :collection-subtitle="collectionSubtitle" :playlist-artwork="playlistArtwork" />
      <p v-if="account.network_reauth_required" role="status" :class="$style['reauth-notice']">
        {{ t('authReauthRequired') }}
        <UiButton variant="ghost" @click="emit('navigate', 'account')">
          {{ t('authAccount') }}
        </UiButton>
      </p>
      <PlaylistTracks
        v-if="section === 'catalog' && account.status === 'active' && selectedPlaylist"
        :key="selectedPlaylist.id" :playlist-id="selectedPlaylist.id" :library-revision="libraryRevision" :save-cover="savePlaylistCover" @collection-subtitle="collectionSubtitle = $event"
        :update-library="updateLibrary" :remove-playlist="removePlaylist" :source-playback="localPlayer"
        :audio-busy="player?.busy ?? false" :download-busy="player?.downloading ?? false" :active-recording-id="player?.activeRecordingId" :playing="player?.playing"
        :downloaded-ids="player?.downloadedIds" :pending-ids="player?.pendingIds" :download-items="player?.downloadItems"
        :like-state="likeState" :like-saving="likeSaving"
        @play-context="(tracks, index, shuffled) => player?.playContext(tracks, index, shuffled)" @download="recording => player?.downloadRecording(recording)"
        @enqueue="enqueue" @toggle-like="toggleLike" @expired="session.loadProfile" @refreshed="refreshPlaylist"
      />
      <template v-else-if="section === 'catalog' && account.status === 'active'">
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
        <HomePlaylistShelf
          v-if="view.kind === 'recent'" :playlists="playlists.items.value"
          @open-playlist="openPlaylist" @open-liked-tracks="openLikedTracks()"
        />
        <CatalogResults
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
          :downloaded-ids="player?.downloadedIds" :pending-ids="player?.pendingIds" :download-items="player?.downloadItems"
          :search-revision="searchRevision" :library-revision="libraryRevision" :active-track-key="player?.activeTrackKey" :queued-downloads="player?.queuedDownloads"
          @remove-download="item => player?.requestRemove({ id: item.recording_id, title: item.title })"
          @album-changed="updateLibrary().catch(() => {})" @collection-subtitle="collectionSubtitle = $event"
          @download-collection="tracks => player?.downloadCollection(tracks)"
          @play-context="(tracks, index, shuffled) => player?.playContext(tracks, index, shuffled)" @download="recording => player?.downloadRecording(recording)"
          @published="show(view)"
          @filter="filterResults"
          @open-catalog="openCatalog"
          @more="load"
          @enqueue="enqueue"
          @add-to-playlist="pickPlaylist"
          @toggle-like="toggleLike"
        />
      </template>
      <DownloadsPanel
        v-else-if="section === 'downloads' && localPlayer" :audio-busy="player?.busy ?? false"
        :download-busy="player?.downloading ?? false" :active-recording-id="player?.activeRecordingId" :playing="player?.playing" @play="item => player?.openManagedTrack(item)"
        @remove="item => player?.requestRemove({ id: item.recording_id, title: item.title })"
      />
      <div v-else-if="section !== 'catalog'" :class="$style['page-content']">
        <slot />
      </div>
    </main>
    <PlaybackPanel
      v-if="account.status === 'active'"
      v-show="queueOpen"
      v-model="queueTab"
      :items="queueItems" :context-items="player?.contextItems ?? []"
      :save-failed="saveFailed"
      :local-audio="localPlayer"
      :audio-busy="player?.busy" :active-queue-id="player?.activeQueueId" :playing="player?.playing"
      :downloaded-ids="player?.downloadedIds" :pending-ids="player?.pendingIds" :download-items="player?.downloadItems" :download-busy="player?.downloading"
      @download="recording => player?.downloadRecording(recording)"
      @close="queueOpen = false" @move="queue.move" @play-context="item => player?.toggleContextItem(item)"
      @remove="queue.remove"
      @open-recording="openQueuedRecording" @play-item="id => player?.playQueueItem(id)"
    />
    <div v-if="account.status === 'active' && !localPlayer" :class="$style['queue-fallback']">
      <UiIconButton id="toggle-playback-panel" :label="t('playbackPanel')" :pressed="queueOpen" :aria-expanded="queueOpen" aria-controls="playback-panel" @click="queueOpen = !queueOpen">
        <ListMusic :size="19" aria-hidden="true" />
      </UiIconButton>
    </div>
    <LocalPlayer
      v-if="account.status === 'active'" ref="player" :queue-open="queueOpen" :queue-items="queueItems"
      :like-state="likeState" :like-saving="likeSaving" :like-error="likeError" @toggle-like="toggleLike"
      @toggle-queue="queueOpen = !queueOpen" @available="localPlayer = $event" @alternatives="searchAlternatives"
    />
  </div>
</template>

<style module lang="scss">
@use '../../../shared/styles/breakpoints' as screen;

.workspace {
  --library-width: clamp(12rem, 18vw, 19rem);

  display: grid;
  grid-template-columns: var(--library-width) minmax(0, 1fr);
  grid-template-rows: auto minmax(0, 1fr);
  block-size: 100vh;
  block-size: 100dvh;
  gap: var(--space-sm);
  padding: var(--space-sm);
}

.workspace[data-library-layout='compact'] {
  --library-width: 3.75rem;
}

.workspace.with-queue {
  grid-template-columns: var(--library-width) minmax(0, 3fr) minmax(14rem, 1.15fr);
}

.workspace.with-player {
  grid-template-rows: auto minmax(0, 1fr) auto;
}

.queue-fallback {
  grid-column: 1 / -1;
  display: flex;
  justify-content: flex-end;
}

.main {
  overflow: auto;
  border: var(--border-width) solid var(--color-panel-border);
  border-radius: var(--radius-panel);
  min-inline-size: 0;
  display: flex;
  flex-direction: column;
  background: var(--color-elevated);
  background-image: var(--fill-canvas);
  box-shadow: var(--panel-shadow);
}

.reauth-notice {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--space-sm);
  padding-inline: var(--space-md);
}

.page-content {
  inline-size: min(100%, 48rem);
  padding: clamp(1rem, 3vw, 2rem);
}

.playlist-picker {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--space-sm);
  padding: var(--space-md);
}

.playlist-picker select {
  min-inline-size: 0;
  min-block-size: var(--control-size);
  border-radius: var(--radius-control);
  background: var(--color-field);
  color: var(--color-text-primary);
}

.playlist-picker p {
  flex-basis: 100%;
  color: var(--color-error);
}

@include screen.screen-max(tablet) {
  .workspace, .workspace.with-queue, .workspace.with-player {
    block-size: auto;
    min-block-size: 100dvh;
    grid-template-columns: minmax(0, 1fr);
    grid-template-rows: auto auto minmax(18rem, 1fr);
  }

}
</style>
