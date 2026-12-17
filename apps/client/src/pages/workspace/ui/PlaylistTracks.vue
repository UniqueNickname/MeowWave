<script setup lang="ts">
import type { PlaybackTrack } from '../../../entities/playback-queue'
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { CatalogDestination, CatalogTrack, DiscoveryDestination, DownloadItem, Playlist, PlaylistItem } from '../../../shared/platform'
import type { PlaylistCollection } from '../model/playlistCollection'
import { Ellipsis, Image as ImageIcon, Pencil, Trash2 } from '@lucide/vue'
import { computed, nextTick, onMounted, onUnmounted, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { CatalogRow } from '../../../entities/catalog-entry'
import { catalogPlaybackTracks } from '../../../entities/playback-queue'
import { readLocalSnapshot, rememberBounded, sameSnapshot } from '../../../shared/collections'
import { editPlaylist, isSessionInvalidated, movePlaylistItem, removePlaylistItem, requiresProfileRefresh } from '../../../shared/platform'
import { notify, UiButton, UiCollectionActions, UiField, UiIconButton, UiModal, UiTrackList, UiTrackRow } from '../../../shared/ui'
import { playlistDuration, playlistPlayback, readPlaylistCollection } from '../model/playlistCollection'
import PlaylistCoverPicker from './PlaylistCoverPicker.vue'
import PlaylistDownloadAction from './PlaylistDownloadAction.vue'
import PlaylistTrackActions from './PlaylistTrackActions.vue'

const props = defineProps<{
  playlistId: string
  snapshotCache: Map<string, PlaylistCollection>
  sourcePlayback: boolean
  audioBusy: boolean
  downloadBusy: boolean
  downloadedIds?: ReadonlySet<string>
  downloadItems?: DownloadItem[]
  pendingIds?: ReadonlySet<string>
  activeRecordingId?: string
  playing?: boolean
  likeSaving: boolean
  likeState: (track: CatalogTrack) => CatalogTrack['like']
  libraryRevision: number
  updateLibrary: () => Promise<void>
  removePlaylist: (playlist: Playlist, operationId: string, cached: boolean) => Promise<void>
}>()
const emit = defineEmits<{ expired: []; refreshed: [playlist: Playlist]; playContext: [tracks: PlaybackTrack[], index: number, shuffled?: boolean]; collectionSubtitle: [subtitle: string]; open: [destination: CatalogDestination | DiscoveryDestination]; download: [recording: CatalogTrack]; enqueue: [recording: CatalogTrack]; toggleLike: [recording: CatalogTrack] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const items = ref<PlaylistItem[]>([])
const cached = ref(false)
const changesPending = ref(false)
const version = ref<number | null>(null)
const loading = ref(false)
const checkingLocal = ref(false)
const refreshing = ref(false)
const error = ref<keyof Messages>()
const editError = ref<keyof Messages>()
const editing = ref(false)
const editDisabled = computed(() => loading.value || refreshing.value || editing.value || Boolean(error.value))
const playlist = ref<Playlist>()
const optionsOpen = ref(false)
const playingCollection = ref(false)
const coverOpen = ref(false)
let disposed = false

const snapshots = props.snapshotCache
const complete = computed(() => playlist.value && items.value.length === playlist.value.item_count ? items.value : undefined)

function completeItems() {
  if (!complete.value) return Promise.reject(new Error('Incomplete playlist'))
  return Promise.resolve([...complete.value])
}

watch([playlist, items], () => {
  const card = playlist.value
  if (!card) return
  const count = t('playlistItemCount', { count: card.item_count })
  const ms = playlistDuration(items.value, card.item_count)
  emit('collectionSubtitle', ms === undefined ? count : `${count} · ${t('collectionDuration', { hours: Math.floor(ms / 3600000), minutes: Math.floor(ms / 60000) % 60 })}`)
}, { immediate: true })

function play(index: number) {
  const selected = items.value[index]
  const card = playlist.value
  if (!selected?.recording || !card || playingCollection.value) return
  playingCollection.value = true
  try {
    const list = complete.value
    if (!list) return
    if (disposed || card.revision !== playlist.value?.revision) return
    const result = playlistPlayback(list, selected.id)
    if (result) emit('playContext', result.tracks, result.index)
  } catch {
    if (!disposed) notify.error(t('playlistLoadError'))
  } finally {
    playingCollection.value = false
  }
}
const editCard = ref<Playlist>()
const title = ref('')
const description = ref('')
const metadataPatch = computed(() => {
  const original = editCard.value
  const label = title.value === original?.title ? title.value : title.value.trim()
  return {
    title: label === original?.title ? undefined : label,
    description: description.value === (original?.description ?? '') ? undefined : description.value,
  }
})
const metadataChanged = computed(() => metadataPatch.value.title !== undefined || metadataPatch.value.description !== undefined)
const renameField = ref<InstanceType<typeof UiField>>()
const deleteCard = ref<Playlist>()
const deleteForm = ref<HTMLFormElement>()
const deleteTrigger = ref<InstanceType<typeof UiButton>>()
let deleteOperation: { version: number; id: string } | undefined
let renameOperation: { body: string; version: number; id: string } | undefined
let loadedRevision = props.libraryRevision
const pending = new Map<string, { key: string, version: number, cached: boolean }>()

function openOptions() {
  optionsOpen.value = true

}

function closeOptions() {
  if (editing.value) return

  optionsOpen.value = false
  coverOpen.value = false
  editCard.value = undefined
  deleteCard.value = undefined
}

let coverOperation: { cover: string; version: number; id: string } | undefined
async function changeCover(cover: string) {
  const card = playlist.value
  if (!card || disposed || editDisabled.value) return
  if (coverOperation?.cover !== cover || coverOperation.version !== card.revision) {
    coverOperation = { cover, version: card.revision, id: crypto.randomUUID() }
  }
  const operation = coverOperation
  const send = () => editPlaylist(card.id, operation.id, operation.version, { cover })
  editing.value = true
  try {
    const updated = await send().catch(async (reason: unknown) => {
      if (cached.value || !navigator.onLine || !['SERVER_UNREACHABLE', 'PLAYLIST_NOT_FOUND', 'SYNC_CONFLICT'].includes(String(reason))) throw reason
      await props.updateLibrary().catch((error: unknown) => { if (error !== 'OUTBOX_CONFLICT') throw error })
      if (disposed) return undefined
      return send()
    })
    if (disposed || !updated) return
    coverOperation = undefined
    playlist.value = updated
    emit('refreshed', updated)
    notify.success(t('playlistCoverSaved'))
    editing.value = false
    closeOptions()
    await load()
    if (!disposed && navigator.onLine) void props.updateLibrary().catch(() => undefined)
  } catch (reason) {
    if (!disposed) {
      notify.error(t('playlistCoverFailed'))
      if (requiresProfileRefresh(reason)) emit('expired')
    }
  } finally {
    editing.value = false
  }
}

async function playAll(shuffled: boolean) {
  if (loading.value || playingCollection.value || !playlist.value) return
  playingCollection.value = true
  try {
    const card = playlist.value
    const list = await completeItems()
    if (disposed || card.revision !== playlist.value?.revision) return
    const tracks = catalogPlaybackTracks(list.flatMap(item => item.recording ? [item.recording] : []))
    if (!disposed && tracks.length) emit('playContext', tracks, 0, shuffled)
  } catch {
    if (!disposed) notify.error(t('playlistLoadError'))
  } finally {
    playingCollection.value = false
  }
}

function applyPage(page: PlaylistCollection) {
  if (!sameSnapshot(items.value, page.items)) items.value = page.items
  cached.value = page.cached === true
  changesPending.value = Boolean(page.playlist.pending_removals || page.playlist.pending_insertions || page.pending_moves)
  version.value = page.playlist.revision
  playlist.value = page.playlist
  rememberBounded(snapshots, props.playlistId, page)
  emit('refreshed', page.playlist)
}

async function load(preferLocal = false) {
  if (loading.value || refreshing.value) return
  const id = props.playlistId
  const active = () => !disposed && props.playlistId === id && props.snapshotCache === snapshots
  loading.value = !playlist.value
  refreshing.value = Boolean(playlist.value)
  error.value = undefined
  try {
    if (preferLocal) {
      checkingLocal.value = true
      const local = await readLocalSnapshot(() => readPlaylistCollection(id, active, true), active)
      if (!active()) return
      checkingLocal.value = false
      if (local) {
        applyPage(local)
        loading.value = false
        if (!navigator.onLine) return
        refreshing.value = true
      }
    }
    const page = await readPlaylistCollection(id, active)
    if (active()) applyPage(page)
  } catch (reason) {
    if (!active()) return
    if (reason === 'PLAYLIST_NOT_FOUND' || isSessionInvalidated(reason)) {
      snapshots.delete(props.playlistId)
      playlist.value = undefined
      items.value = []
    }
    if (!playlist.value || !preferLocal || reason === 'SYNC_CONFLICT') {
      error.value = reason === 'SYNC_CONFLICT' ? 'playlistChanged' : 'playlistLoadError'
    }
    if (requiresProfileRefresh(reason)) emit('expired')
  } finally {
    if (active()) {
      checkingLocal.value = false
      loading.value = false
      refreshing.value = false
    }
  }
}

async function showRename() {
  if (!playlist.value) return
  title.value = playlist.value.title
  description.value = playlist.value.description ?? ''
  editCard.value = playlist.value
  await nextTick()
  renameField.value?.focus()
}

async function rename() {
  const card = editCard.value
  if (!card || !title.value.trim() || !metadataChanged.value || editDisabled.value) return
  const patch = metadataPatch.value
  const body = JSON.stringify(patch)
  if (renameOperation?.body !== body || renameOperation.version !== card.revision) {
    renameOperation = { body, version: card.revision, id: crypto.randomUUID() }
  }
  const operation = renameOperation
  const send = () => editPlaylist(props.playlistId, operation.id, operation.version, patch)
  editing.value = true
  editError.value = undefined
  try {
    const updated = await send().catch(async (reason: unknown) => {
      if (cached.value || !navigator.onLine || (reason !== 'SERVER_UNREACHABLE' && reason !== 'PLAYLIST_NOT_FOUND' && reason !== 'SYNC_CONFLICT')) throw reason
      await props.updateLibrary().catch((error: unknown) => { if (error !== 'OUTBOX_CONFLICT') throw error })
      if (disposed) return undefined
      return send()
    })
    if (disposed || !updated) return
    editCard.value = undefined

    optionsOpen.value = false
    renameOperation = undefined
    playlist.value = updated
    emit('refreshed', updated)
    await load()
    if (!disposed && navigator.onLine) void props.updateLibrary().catch(() => undefined)
  } catch (reason) {
    if (disposed) return
    editError.value = reason === 'SYNC_CONFLICT' ? 'playlistChanged' : 'playlistRenameError'
    if (requiresProfileRefresh(reason)) emit('expired')
  } finally {
    editing.value = false
  }
}

async function showDelete() {
  if (!playlist.value || editDisabled.value) return
  editError.value = undefined
  deleteCard.value = playlist.value
  await nextTick()
  deleteForm.value?.querySelector<HTMLButtonElement>('#playlist-delete-cancel')?.focus()
}

async function cancelDelete() {
  deleteCard.value = undefined
  await nextTick()
  deleteTrigger.value?.$el.focus()
}

async function removePlaylist() {
  const card = deleteCard.value
  if (!card || editDisabled.value) return
  if (card.revision !== playlist.value?.revision || card.title !== playlist.value?.title) {
    deleteCard.value = undefined
    editError.value = 'playlistChanged'
    return
  }
  if (deleteOperation?.version !== card.revision) {
    deleteOperation = { version: card.revision, id: crypto.randomUUID() }
  }
  editing.value = true
  editError.value = undefined
  try {
    await props.removePlaylist(card, deleteOperation.id, cached.value)
  } catch (reason) {
    if (disposed) return
    if (reason === 'SYNC_CONFLICT') {
      deleteCard.value = undefined
      editError.value = 'playlistChanged'
      await load()
    } else {
      editError.value = 'playlistDeleteError'
      if (requiresProfileRefresh(reason)) emit('expired')
    }
  } finally {
    editing.value = false
  }
}

watch([() => props.libraryRevision, loading, refreshing, editing], ([revision, reading, updating, writing]) => {
  if (reading || updating || writing || loadedRevision === revision) return
  loadedRevision = revision
  if (playlist.value?.metadata_status) void load()
})

function move(index: number, direction: -1 | 1) {
  const item = items.value[index]
  const neighbor = items.value[index + direction]
  if (!item || !neighbor) return
  const anchor = direction === -1 ? items.value[index - 2]?.id ?? null : neighbor.id
  void edit(item.id, anchor)
}

// An omitted anchor means remove. A null anchor moves the position to the start.
async function edit(itemId: string, anchor?: string | null) {
  if (editDisabled.value || version.value === null) return
  const removing = anchor === undefined
  const editId = JSON.stringify([removing ? 'remove' : 'move', itemId, anchor])
  const operation = pending.get(editId) ?? { key: crypto.randomUUID(), version: version.value, cached: cached.value }
  pending.set(editId, operation)
  editing.value = true
  editError.value = undefined
  try {
    const playlist = removing
      ? await removePlaylistItem(props.playlistId, operation.key, itemId, operation.version, operation.cached)
      : await movePlaylistItem(props.playlistId, operation.key, itemId, anchor, operation.version, operation.cached)
    if (disposed) return
    pending.delete(editId)
    if (removing) items.value = items.value.filter(item => item.id !== itemId)
    emit('refreshed', playlist)
    await load()
  } catch (reason) {
    if (disposed) return
    if (reason === 'SYNC_CONFLICT') {
      pending.delete(editId)
      editError.value = 'playlistChanged'
      await load()
    } else {
      editError.value = removing ? 'playlistRemoveError' : 'playlistMoveError'
      if (requiresProfileRefresh(reason)) emit('expired')
    }
  } finally {
    editing.value = false
  }
}

onMounted(() => {
  const saved = snapshots.get(props.playlistId)
  if (saved) applyPage(saved)
  void load(true)
})
onUnmounted(() => { disposed = true })
</script>

<template>
  <section :class="$style.tracks" :aria-busy="loading || editing" :aria-label="t('playlistContents')">
    <UiCollectionActions :playable="sourcePlayback && items.some(item => item.recording)" :busy="audioBusy || loading || playingCollection" @play="playAll">
      <PlaylistDownloadAction
        v-if="sourcePlayback && playlist" :playlist-id="playlist.id" :title="playlist.title" :items="items" :complete="complete" :remaining="false"
        :disabled="loading || editing || Boolean(error)" :downloaded-ids="downloadedIds" :pending-ids="pendingIds" :update-library="updateLibrary"
      />
      <UiIconButton
        v-if="playlist && !playlist.creation_status && playlist.metadata_status !== 'conflict'"
        id="playlist-options" :label="t('trackActions', { title: playlist.title })" :disabled="editDisabled" @click="openOptions"
      >
        <Ellipsis :size="22" aria-hidden="true" />
      </UiIconButton>
    </UiCollectionActions>
    <UiModal :open="optionsOpen" :dismissible="!editing" :aria-label="t('trackActions', { title: playlist?.title ?? '' })" @close="closeOptions">
      <form v-if="deleteCard" id="playlist-delete-form" ref="deleteForm" aria-labelledby="playlist-delete-question" @submit.prevent="removePlaylist">
        <p id="playlist-delete-question">
          {{ t('playlistDeleteConfirm', { title: deleteCard.title }) }}
        </p>
        <div :class="$style.actions">
          <UiButton id="playlist-delete-cancel" variant="ghost" :disabled="editing" @click="cancelDelete">
            {{ t('playlistCancel') }}
          </UiButton>
          <UiButton type="submit" :disabled="editDisabled">
            {{ t('playlistDelete') }}
          </UiButton>
        </div>
      </form>
      <template v-else-if="playlist">
        <PlaylistCoverPicker v-if="coverOpen" :load-all="completeItems" @select="changeCover" @cancel="coverOpen = false" />
        <form v-else-if="editCard" id="playlist-rename-form" :class="$style['rename-form']" @submit.prevent="rename">
          <UiField id="playlist-rename-title" ref="renameField" v-model="title" :label="t('playlistName')" :max-length="200" :disabled="editing" required />
          <UiField id="playlist-description" v-model="description" :label="t('playlistDescription')" :max-length="2000" :rows="3" :disabled="editing" />
          <div :class="$style.actions">
            <UiButton type="submit" :disabled="editDisabled || !title.trim() || !metadataChanged">
              {{ t('playlistSave') }}
            </UiButton>
            <UiButton variant="ghost" :disabled="editing" @click="editCard = undefined">
              {{ t('playlistCancel') }}
            </UiButton>
          </div>
        </form>
        <div v-else :class="$style.options">
          <UiButton id="playlist-cover" variant="ghost" :disabled="editDisabled" @click="coverOpen = true">
            <ImageIcon :size="18" aria-hidden="true" /> {{ t('playlistCover') }}
          </UiButton>
          <UiButton id="playlist-rename" variant="ghost" :disabled="editDisabled" @click="showRename">
            <Pencil :size="18" aria-hidden="true" /> {{ t('playlistRename') }}
          </UiButton>
          <UiButton id="playlist-delete" ref="deleteTrigger" variant="ghost" :disabled="editDisabled" @click="showDelete">
            <Trash2 :size="18" aria-hidden="true" /> {{ t('playlistDelete') }}
          </UiButton>
          <UiButton variant="ghost" @click="closeOptions">
            {{ t('playlistCancel') }}
          </UiButton>
        </div>
      </template>
      <p v-if="editError" role="alert">
        {{ t(editError) }}
      </p>
    </UiModal>
    <p v-if="cached && !refreshing" role="status">
      {{ t('playlistCached') }}
    </p>
    <p v-if="playlist?.metadata_status === 'conflict'" role="alert">
      {{ t('playlistRenameConflict') }}
    </p>
    <p v-if="changesPending || playlist?.metadata_status === 'pending'" role="status">
      {{ t('playlistChangesPending') }}
    </p>
    <UiTrackList v-if="items.length" ordered show-added actions-width="16rem">
      <li v-for="(item, index) in items" :key="item.id">
        <CatalogRow
          v-if="item.recording" :entry="{ kind: 'recording', recording: item.recording }"
          :position="index + 1" :added-at="item.added_at" show-added :download="downloadItems?.find(download => download.recording_id === item.recording?.id)" :active="activeRecordingId === item.recording.id" :playing="playing" :disabled="audioBusy"
          :play-label="sourcePlayback ? t('trackPlay', { title: item.recording.title }) : undefined"
          navigable @play="play(index)" @open-artist="$emit('open', $event)"
        >
          <template #actions>
            <PlaylistTrackActions
              :recording="item.recording" :title="item.recording.title" :source-playback="sourcePlayback"
              :audio-busy="audioBusy" :download-busy="downloadBusy" :downloaded="downloadedIds?.has(item.recording.id)" :downloading="pendingIds?.has(item.recording.id)" :like="likeState(item.recording)" :like-saving="likeSaving"
              :move-up-disabled="editDisabled || Boolean(deleteCard) || index === 0"
              :move-down-disabled="editDisabled || Boolean(deleteCard) || index === items.length - 1"
              :remove-disabled="editDisabled || Boolean(deleteCard) || Boolean(item.pending_insertion)"
              @download="emit('download', $event)" @toggle-like="emit('toggleLike', $event)"
              @enqueue="emit('enqueue', $event)" @move="move(index, $event)" @remove="edit(item.id)"
            />
          </template>
        </CatalogRow>
        <UiTrackRow v-else show-added :position="index + 1" :title="t('playlistTrackUnavailable')">
          <template #actions>
            <PlaylistTrackActions
              :title="t('playlistTrackUnavailable')" :source-playback="false" :audio-busy="audioBusy"
              :download-busy="downloadBusy" :like-saving="likeSaving"
              :move-up-disabled="editDisabled || Boolean(deleteCard) || index === 0"
              :move-down-disabled="editDisabled || Boolean(deleteCard) || index === items.length - 1"
              :remove-disabled="editDisabled || Boolean(deleteCard) || Boolean(item.pending_insertion)"
              @move="move(index, $event)" @remove="edit(item.id)"
            />
          </template>
        </UiTrackRow>
      </li>
    </UiTrackList>
    <p v-else-if="!loading && !error">
      {{ t('playlistEmpty') }}
    </p>
    <p v-if="loading && !checkingLocal && !playlist" role="status">
      {{ t('playlistLoading') }}
    </p>
    <p v-if="error" role="alert">
      {{ t(error) }}
    </p>
    <p v-if="editError && !optionsOpen" role="alert">
      {{ t(editError) }}
    </p>
    <UiButton v-if="error" id="playlist-items-more" variant="ghost" :disabled="loading || editing" @click="load()">
      {{ t('authRetry') }}
    </UiButton>
    <UiButton v-if="cached && !refreshing && !error" variant="ghost" :disabled="loading || editing" @click="load()">
      {{ t('playlistReload') }}
    </UiButton>
  </section>
</template>

<style module lang="scss" src="./PlaylistTracks.module.scss" />
