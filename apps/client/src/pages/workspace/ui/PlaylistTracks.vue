<script setup lang="ts">
import type { PlaybackTrack, TrackMenuTarget } from '../../../entities/playback-queue'
import type { CollectionCache } from '../../../shared/collections'
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { CatalogDestination, CatalogTrack, DiscoveryDestination, DownloadItem, Playlist, PlaylistItem } from '../../../shared/platform'
import type { PlaylistCollection } from '../model/playlistCollection'
import { Ellipsis, Image as ImageIcon, Pencil, Trash2 } from '@lucide/vue'
import { computed, nextTick, onScopeDispose, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { CatalogRow } from '../../../entities/catalog-entry'
import { catalogPlaybackTracks, TrackMenuButton, trackMenuTarget } from '../../../entities/playback-queue'
import { usePriorityDownloadRows } from '../../../features/manage-downloads'
import { editPlaylist, removePlaylistItem, requiresProfileRefresh } from '../../../shared/platform'
import { contextMenuArtwork, desktopContextMenu, notify, UiButton, UiCollectionActions, UiContextMenuHeader, UiField, UiIconButton, UiModal, UiTrackList, UiTrackRow } from '../../../shared/ui'
import { playlistDuration, playlistPlayback } from '../model/playlistCollection'
import { usePlaylistContents } from '../model/usePlaylistContents'
import PlaylistCoverPicker from './PlaylistCoverPicker.vue'
import PlaylistDownloadAction from './PlaylistDownloadAction.vue'
import PlaylistTrackActions from './PlaylistTrackActions.vue'

const props = defineProps<{
  playlistId: string
  snapshotCache: CollectionCache<string, PlaylistCollection>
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
  playlistRevision: number
  updateLibrary: () => Promise<void>
  removePlaylist: (playlist: Playlist, operationId: string, cached: boolean) => Promise<void>
}>()
const emit = defineEmits<{ expired: []; refreshed: [playlist: Playlist]; playContext: [tracks: PlaybackTrack[], index: number, shuffled?: boolean]; collectionSubtitle: [subtitle: string]; open: [destination: CatalogDestination | DiscoveryDestination]; download: [recording: CatalogTrack]; toggleLike: [recording: CatalogTrack] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const editError = ref<keyof Messages>()
const editing = ref(false)
const { items, visibleItems, hasMore, complete, playlist, cached, changesPending, version, loading, checkingLocal, refreshing, loadingMore, completing, error, load, loadMore, completeItems } = usePlaylistContents({
  id: () => props.playlistId,
  cache: () => props.snapshotCache,
  revision: () => props.libraryRevision,
  playlistRevision: () => props.playlistRevision,
  editing: () => editing.value,
  refreshed: card => emit('refreshed', card),
  expired: () => emit('expired'),
})
usePriorityDownloadRows(() => props.sourcePlayback ? visibleItems.value.flatMap(item => item.recording ? [item.recording.id] : []) : [])
const editDisabled = computed(() => editing.value || loadingMore.value || completing.value || Boolean(error.value))
const trackEditDisabled = computed(() => editDisabled.value || loading.value || refreshing.value)
const optionsOpen = ref(false)
const contextOptions = ref(false)
const optionsArtwork = ref<string>()
const playingCollection = ref(false)
const coverOpen = ref(false)
let disposed = false
onScopeDispose(() => { disposed = true })
const sentinel = ref<HTMLElement>()
const canLoadMore = computed(() => hasMore.value && !loading.value && !refreshing.value && !loadingMore.value && !completing.value && !editing.value && !error.value)
watch([sentinel, visibleItems, canLoadMore], ([element], _, onCleanup) => {
  if (!element || !canLoadMore.value) return
  if (typeof IntersectionObserver !== 'undefined') {
    const observer = new IntersectionObserver((entries) => {
      if (entries.some(entry => entry.isIntersecting) && canLoadMore.value) void loadMore()
    })
    observer.observe(element)
    onCleanup(() => observer.disconnect())
    return
  }
  const root = element.closest('main')
  if (!root) return
  const onScroll = () => {
    if (canLoadMore.value && element.getBoundingClientRect().top <= root.getBoundingClientRect().bottom) void loadMore()
  }
  root.addEventListener('scroll', onScroll, { passive: true })
  onCleanup(() => root.removeEventListener('scroll', onScroll))
}, { flush: 'post' })

watch([playlist, items], () => {
  const card = playlist.value
  if (!card) return
  const count = t('playlistItemCount', { count: card.item_count })
  const ms = playlistDuration(items.value, card.item_count)
  emit('collectionSubtitle', ms === undefined ? count : `${count} · ${t('collectionDuration', { hours: Math.floor(ms / 3600000), minutes: Math.floor(ms / 60000) % 60 })}`)
}, { immediate: true })

async function play(index: number) {
  const selected = visibleItems.value[index]
  const card = playlist.value
  if (!selected?.recording || !card || playingCollection.value) return
  playingCollection.value = true
  try {
    const list = await completeItems()
    if (disposed || card.id !== playlist.value?.id || card.revision !== playlist.value?.revision) return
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
const pendingRemovals = new Map<string, { key: string, version: number, cached: boolean }>()

function openOptions() {
  contextOptions.value = desktopContextMenu()
  optionsArtwork.value = contextMenuArtwork(document.activeElement)
  optionsOpen.value = true
}

function closeOptions() {
  if (editing.value) return

  optionsOpen.value = false
  coverOpen.value = false
  editCard.value = undefined
  deleteCard.value = undefined
}

const coverConfirmation = ref<{ id: string; cover: string; revision: number }>()
watch(playlist, (card) => {
  const expected = coverConfirmation.value
  if (!card || !expected || card.id !== expected.id) return
  if (card.metadata_status === 'conflict') {
    coverConfirmation.value = undefined
    notify.error(t('playlistCoverFailed'))
  } else if (!card.metadata_status && card.revision > expected.revision && card.cover === expected.cover) {
    coverConfirmation.value = undefined
    notify.success(t('playlistCoverSaved'))
  }
})
let coverOperation: { cover: string; version: number; id: string } | undefined
async function changeCover(cover: string) {
  const card = playlist.value
  if (!card || disposed || editDisabled.value) return
  if (coverOperation?.cover !== cover || coverOperation.version !== card.revision) {
    coverOperation = { cover, version: card.revision, id: crypto.randomUUID() }
  }
  if (card.cover === cover && !card.metadata_status) {
    coverOperation = undefined
    closeOptions()
    return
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
    coverConfirmation.value = { id: card.id, cover, revision: operation.version }
    playlist.value = updated
    emit('refreshed', updated)
    if (updated.metadata_status === 'pending') notify.success(t('playlistCoverPending'))
    editing.value = false
    closeOptions()
    await load(!navigator.onLine)
    if (!disposed && navigator.onLine) {
      await props.updateLibrary().catch(() => undefined)
      if (!disposed) await load()
    }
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
    if (disposed || card.id !== playlist.value?.id || card.revision !== playlist.value?.revision) return
    const tracks = catalogPlaybackTracks(list.flatMap(item => item.recording ? [item.recording] : []))
    if (!disposed && tracks.length) emit('playContext', tracks, 0, shuffled)
  } catch {
    if (!disposed) notify.error(t('playlistLoadError'))
  } finally {
    playingCollection.value = false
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

function canRemoveTrack(itemId: string) {
  return !disposed && !trackEditDisabled.value && !deleteCard.value && version.value !== null
    && items.value.some(item => item.id === itemId && !item.pending_insertion)
}

function menuTarget(item: PlaylistItem): TrackMenuTarget {
  const target = item.recording
    ? trackMenuTarget({ kind: 'catalog', recording: item.recording })
    : { title: t('playlistTrackUnavailable') }
  return {
    ...target,
    ...(item.recording && playlist.value && !playlist.value.creation_status && playlist.value.metadata_status !== 'conflict' && !item.pending_insertion ? {
      playlistCover: {
        disabled: () => !canRemoveTrack(item.id) || playlist.value?.cover === item.recording_id,
        run: () => { if (canRemoveTrack(item.id)) void changeCover(item.recording_id) },
      },
    } : {}),
    playlistRemove: {
      disabled: () => !canRemoveTrack(item.id),
      run: () => { void removeTrack(item.id) },
    },
  }
}

async function removeTrack(itemId: string) {
  const revision = version.value
  if (revision === null || !canRemoveTrack(itemId)) return
  const operation = pendingRemovals.get(itemId) ?? { key: crypto.randomUUID(), version: revision, cached: cached.value }
  pendingRemovals.set(itemId, operation)
  editing.value = true
  editError.value = undefined
  try {
    const updated = await removePlaylistItem(props.playlistId, operation.key, itemId, operation.version, operation.cached)
    if (disposed) return
    pendingRemovals.delete(itemId)
    items.value = items.value.filter(item => item.id !== itemId)
    emit('refreshed', updated)
    await load()
  } catch (reason) {
    if (disposed) return
    if (reason === 'SYNC_CONFLICT') {
      pendingRemovals.delete(itemId)
      editError.value = 'playlistChanged'
      await load()
    } else {
      editError.value = 'playlistRemoveError'
      if (requiresProfileRefresh(reason)) emit('expired')
    }
  } finally {
    editing.value = false
  }
}
</script>

<template>
  <section :class="$style.tracks" :aria-busy="loading || loadingMore || completing || editing" :aria-label="t('playlistContents')">
    <UiCollectionActions header-target="collection-header-actions" :playable="sourcePlayback && (items.some(item => item.recording) || hasMore)" :busy="audioBusy || loading || editing || completing || playingCollection" @play="playAll">
      <PlaylistDownloadAction
        v-if="sourcePlayback && playlist" :playlist-id="playlist.id" :title="playlist.title" :items="items" :complete="complete" :remaining="hasMore"
        :disabled="loading || editing || Boolean(error)" :downloaded-ids="downloadedIds" :pending-ids="pendingIds" :update-library="updateLibrary"
      />
      <UiIconButton
        v-if="playlist && !playlist.creation_status && playlist.metadata_status !== 'conflict'"
        id="playlist-options" :label="t('trackActions', { title: playlist.title })" :disabled="editing" @click="openOptions"
      >
        <Ellipsis :size="22" aria-hidden="true" />
      </UiIconButton>
    </UiCollectionActions>
    <UiModal :open="optionsOpen" :dismissible="!editing" :placement="contextOptions && !coverOpen && !editCard && !deleteCard ? 'start' : undefined" :aria-label="t('trackActions', { title: playlist?.title ?? '' })" @close="closeOptions">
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
        <div v-else :class="[$style.options, { [$style.contextual]: contextOptions }]">
          <UiContextMenuHeader v-if="contextOptions" :title="playlist.title" :subtitle="t('libraryPlaylistSubtitle', { count: playlist.item_count }, playlist.item_count)" :artwork="optionsArtwork" :close-label="t('close')" @close="closeOptions" />
          <UiButton id="playlist-cover" variant="ghost" :disabled="editDisabled" @click="coverOpen = true">
            <ImageIcon :size="18" aria-hidden="true" /> {{ t('playlistCover') }}
          </UiButton>
          <UiButton id="playlist-rename" variant="ghost" :disabled="editDisabled" @click="showRename">
            <Pencil :size="18" aria-hidden="true" /> {{ t('playlistRename') }}
          </UiButton>
          <UiButton id="playlist-delete" ref="deleteTrigger" variant="ghost" :disabled="editDisabled" @click="showDelete">
            <Trash2 :size="18" aria-hidden="true" /> {{ t('playlistDelete') }}
          </UiButton>
          <UiButton v-if="!contextOptions" variant="ghost" @click="closeOptions">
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
    <p v-if="completing" role="status">
      {{ t('playlistTracksLoading') }}
    </p>
    <UiTrackList v-if="items.length" ordered show-added>
      <li v-for="(item, index) in visibleItems" :key="item.id">
        <CatalogRow
          v-if="item.recording" :entry="{ kind: 'recording', recording: item.recording }"
          :position="index + 1" :added-at="item.added_at" show-added :download="downloadItems?.find(download => download.recording_id === item.recording?.id)" :active="activeRecordingId === item.recording.id" :playing="playing" :disabled="audioBusy || playingCollection || completing || editing"
          :play-label="sourcePlayback ? t('trackPlay', { title: item.recording.title }) : undefined"
          navigable @play="play(index)" @open-artist="$emit('open', $event)"
        >
          <template #actions>
            <PlaylistTrackActions
              :recording="item.recording" :title="item.recording.title" :source-playback="sourcePlayback"
              :audio-busy="audioBusy" :download-busy="downloadBusy" :downloaded="downloadedIds?.has(item.recording.id)" :downloading="pendingIds?.has(item.recording.id)" :like="likeState(item.recording)" :like-saving="likeSaving"
              @download="emit('download', $event)" @toggle-like="emit('toggleLike', $event)"
            />
          </template>
          <template #menu>
            <TrackMenuButton :target="menuTarget(item)" />
          </template>
        </CatalogRow>
        <UiTrackRow v-else show-added :position="index + 1" :title="t('playlistTrackUnavailable')">
          <template #menu>
            <TrackMenuButton :target="menuTarget(item)" />
          </template>
        </UiTrackRow>
      </li>
    </UiTrackList>
    <div v-if="hasMore" ref="sentinel" :class="$style.sentinel" aria-hidden="true" />
    <p v-if="!items.length && !loading && !error">
      {{ t('playlistEmpty') }}
    </p>
    <p v-if="loading && !checkingLocal && !playlist" role="status">
      {{ t('playlistLoading') }}
    </p>
    <p v-if="loadingMore" role="status">
      {{ t('playlistTracksLoading') }}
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
