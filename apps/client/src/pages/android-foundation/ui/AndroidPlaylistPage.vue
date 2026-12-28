<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { AndroidDownloadControl, AndroidDownloadRow, AndroidDownloadSnapshot, AndroidPlaybackSource, AndroidTrack } from '../../../shared/platform'
import { Download, Ellipsis, Heart, Pencil, Play, Shuffle, Trash2 } from '@lucide/vue'
import { computed, onMounted, onUnmounted, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { enforceCollectionSize } from '../../../shared/collections'
import { androidAccount } from '../../../shared/platform'
import { UiButton, UiField, UiIconButton, UiModal } from '../../../shared/ui'
import { readyTrackFormats } from '../model/androidTrackPresentation'
import AndroidMobileActionSheet from './AndroidMobileActionSheet.vue'
import AndroidMobileCover from './AndroidMobileCover.vue'
const props = defineProps<{ id: string, savedMode?: boolean, saved?: AndroidDownloadSnapshot, more?: () => Promise<void>, moreBusy?: boolean, downloadError?: string, busy: boolean, username?: string, currentRecordingId?: string, downloadRows?: AndroidDownloadRow[], likedIds?: ReadonlySet<string>, queue: (source: AndroidPlaybackSource, shuffle?: boolean, start?: string) => Promise<void>, download: (command: AndroidDownloadControl) => Promise<void> }>()
const emit = defineEmits<{ deleted: [], cover: [id?:string], actions: [track: AndroidTrack] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
interface Track { itemId: string, recording: string, title: string, artist: string, track: AndroidTrack }
const entries = ref<Track[]>([])
const tracks = computed<Track[]>(() => props.savedMode
  ? (props.saved?.items ?? []).filter(row => row.state === 'ready').map(row => ({
      itemId: row.recording_id, recording: row.recording_id, title: row.title, artist: row.artist,
      track: { id: row.recording_id, title: row.title, artists: [], metadata: { release_id: row.release_id ?? undefined } },
    }))
  : entries.value)
const source = computed<AndroidPlaybackSource>(() => props.savedMode ? { source: 'downloaded' } : { source: 'playlist', playlist_id: props.id })
const title = ref('')
const count = ref(0)
const coverRecording = ref<string>()
const editing = ref(false)
const menu = ref(false)
const deleting = ref(false)
const selected = ref<Track>()
const formats = computed(() => readyTrackFormats(props.downloadRows))
const draftName = ref('')
const next = ref<number | null>(null)
const loading = ref(false)
const failed = ref(false)
let generation = 0
let revision: unknown
async function load(reset = false) {
  if (!reset && (loading.value || next.value === null || failed.value || editing.value || deleting.value)) return
  const token = ++generation
  loading.value = true
  failed.value = false
  try {
    const offset = reset ? 0 : next.value ?? 0
    const page = await androidAccount.playlistRead(props.id, offset, 20)
    if (token !== generation) return
    if (!page.playlist || page.playlist_id !== props.id) throw new Error('not found')
    const expectedCount = Number(page.playlist.item_count) || 0
    enforceCollectionSize(expectedCount)
    if (!reset && (page.playlist.revision !== revision || expectedCount !== count.value)) throw new Error('Playlist changed')
    if (page.next_offset !== null && (!Number.isSafeInteger(page.next_offset) || page.next_offset <= offset || !page.items.length)) throw new Error('Repeated playlist offset')
    enforceCollectionSize((reset ? 0 : tracks.value.length) + page.items.length)
    const rows = await Promise.all(page.items.map(async item => {
      const recording = String(item.recording_id)
      const meta = typeof item.metadata === 'object' && item.metadata ? item.metadata as Record<string,unknown> : (await androidAccount.recording(recording)).recording
      const title = typeof meta?.title === 'string' ? meta.title : t('androidMobile.unknown')
      const artists = Array.isArray(meta?.artists) ? meta.artists : []
      return { itemId: String(item.id), recording, title, artist: artists.map(person => person.name).filter(Boolean).join(', '), track: { id: recording, title, artists: artists.filter(person => typeof person.id === 'string' && typeof person.name === 'string'), duration_ms: typeof meta?.duration_ms === 'number' ? meta.duration_ms : undefined, metadata: meta?.metadata as AndroidTrack['metadata'] } }
    }))
    if (token !== generation) return
    const known = new Set(reset ? [] : tracks.value.map(row => row.itemId))
    for (const row of rows) {
      if (known.has(row.itemId)) throw new Error('Repeated playlist position')
      known.add(row.itemId)
    }
    entries.value = [...(reset ? [] : tracks.value), ...rows]
    revision = page.playlist.revision
    title.value = String(page.playlist.title ?? '')
    coverRecording.value = typeof page.playlist.cover_recording_id === 'string' ? page.playlist.cover_recording_id : tracks.value[0]?.recording
    emit('cover',coverRecording.value)
    count.value = expectedCount
    next.value = page.next_offset
  } catch { if (token === generation) failed.value = true }
  finally { if (token === generation) loading.value = false }
}
async function remove(itemId: string) {
  try {
    const result = await androidAccount.playlistMutate(props.id, { action: 'remove', item_id: itemId })
    if (result.conflict) throw new Error('conflict')
    await load(true)
  } catch { failed.value = true }
}
async function rename() {
  if (!draftName.value.trim()) return
  try {
    const result = await androidAccount.playlistMutate(props.id, {action:'edit', title:draftName.value.trim()})
    if (result.conflict) throw new Error('conflict')
    editing.value = false
    await load(true)
  } catch { failed.value = true }
}
async function erase() {
  try {
    const result = await androidAccount.playlistMutate(props.id, {action:'delete'})
    if (result.conflict) throw new Error('conflict')
    deleting.value = false
    emit('deleted')
  } catch { failed.value = true }
}
onMounted(() => { if (!props.savedMode) void load(true) })
watch([() => props.saved, () => props.moreBusy, () => props.busy], () => {
  if (!props.savedMode) return
  title.value = t('androidMobile.saved')
  count.value = props.saved?.ready_count ?? 0
  coverRecording.value = tracks.value[0]?.recording
  if (!tracks.value.length && props.saved?.next_offset != null && !props.moreBusy && !props.busy && !props.downloadError) void props.more?.()
}, { immediate: true })
watch([next, loading, failed, editing, deleting], (_, __, onCleanup) => {
  if (next.value === null || loading.value || failed.value || editing.value || deleting.value) return
  const timer = setTimeout(() => { void load() }, 0)
  onCleanup(() => clearTimeout(timer))
}, { flush: 'post' })
onUnmounted(() => { generation++ })
</script>

<template>
  <section :class="$style.page">
    <div :class="$style.hero">
      <span :class="$style.artwork"><AndroidMobileCover kind="playlist" :recording-id="coverRecording" :release-id="tracks.find(row => row.recording === coverRecording)?.track.metadata?.release_id" /></span>
      <div :class="$style.heading">
        <h2>{{ title }}</h2>
        <span v-if="username" :class="$style.owner">{{ username }}</span>
        <span>{{ t('androidPersonal.trackCount',{count}) }}</span>
      </div>
      <div :class="$style.actions">
        <UiButton variant="primary" :aria-label="t('androidPlayer.playAll')" :disabled="busy || !count" @click="queue(source)">
          <Play :size="18" />{{ t('androidPlayer.play') }}
        </UiButton>
        <UiIconButton :label="t('androidPlayer.shuffleAll')" :disabled="busy || !count" @click="queue(source,true)">
          <Shuffle />
        </UiIconButton>
        <UiIconButton v-if="!savedMode" :label="t('androidMobile.moreActions')" @click="menu = true">
          <Ellipsis />
        </UiIconButton>
        <UiIconButton v-if="!savedMode" :label="t('androidMobile.downloadPlaylist')" :disabled="busy || !count" @click="download({action:'enqueue_playlist',playlist_id:id,allow_metered:false})">
          <Download />
        </UiIconButton>
      </div>
    </div>
    <section :class="$style.panel">
      <h2>{{ t('androidMobile.tracks') }}</h2>
      <p v-if="failed" role="alert">
        {{ t('androidMobile.error') }} <UiButton @click="load(true)">
          {{ t('authRetry') }}
        </UiButton>
      </p>
      <p v-else-if="loading && !tracks.length" role="status">
        {{ t('androidMobile.loading') }}
      </p>
      <p v-else-if="savedMode && !tracks.length && (!saved || saved.next_offset != null)" role="status">
        {{ t(downloadError || 'androidMobile.loading') }}
      </p>
      <p v-else-if="!tracks.length">
        {{ t('androidMobile.noTracks') }}
      </p>
      <div v-for="row in tracks" :key="row.itemId" :class="[$style.row, { [$style.current]: row.recording === currentRecordingId }]">
        <button type="button" :class="$style.track" :disabled="busy" @click="queue(source,false,row.recording)">
          <span :class="$style.icon"><AndroidMobileCover :id="row.recording" :release-id="row.track.metadata?.release_id" kind="recording" /></span><span :class="$style.text"><strong>{{ row.title }}</strong><span>{{ row.artist }}</span></span>
        </button>
        <span v-if="formats.get(row.recording)" :class="$style.format">{{ formats.get(row.recording) }}</span>
        <Heart v-if="likedIds?.has(row.recording)" :class="$style.liked" :size="18" fill="currentColor" aria-hidden="true" />
        <UiIconButton :label="t('androidMobile.moreActions')" @click="savedMode ? emit('actions', row.track) : selected = row">
          <Ellipsis :size="20" />
        </UiIconButton>
      </div>
      <UiButton v-if="savedMode && saved?.next_offset != null" :disabled="moreBusy || busy" @click="more?.()">
        {{ t(downloadError ? 'authRetry' : 'androidMobile.more') }}
      </UiButton>
      <p v-if="loading && tracks.length" role="status">
        {{ t('androidMobile.loading') }}
      </p>
    </section>
    <AndroidMobileActionSheet v-if="selected" :id="selected.recording" kind="recording" :title="selected.title" :subtitle="selected.artist" @close="selected = undefined">
      <div data-mobile-sheet-group>
        <button type="button" data-mobile-sheet-action :disabled="busy" @click="download({action:'enqueue',recording_id:selected.recording,allow_metered:false});selected = undefined">
          <Download :size="20" />{{ t('androidDownloads.download') }}
        </button>
        <button type="button" data-mobile-sheet-action @click="$emit('actions',selected.track);selected = undefined">
          <Ellipsis :size="20" />{{ t('androidMobile.moreActions') }}
        </button>
      </div>
      <div data-mobile-sheet-group>
        <button type="button" data-mobile-sheet-action data-danger :disabled="busy || loading" @click="remove(selected.itemId);selected = undefined">
          <Trash2 :size="20" />{{ t('androidMobile.removeTrack') }}
        </button>
      </div>
    </AndroidMobileActionSheet>
    <AndroidMobileActionSheet v-if="menu" kind="playlist" :recording-id="coverRecording" :title="title" :subtitle="username" @close="menu = false">
      <div data-mobile-sheet-group>
        <button type="button" data-mobile-sheet-action @click="menu = false;draftName = title;editing = true">
          <Pencil :size="20" />{{ t('androidMobile.editPlaylist') }}
        </button>
        <button type="button" data-mobile-sheet-action :disabled="busy || !count" @click="download({action:'enqueue_playlist',playlist_id:id,allow_metered:false});menu = false">
          <Download :size="20" />{{ t('androidMobile.downloadPlaylist') }}
        </button>
      </div>
      <div data-mobile-sheet-group>
        <button type="button" data-mobile-sheet-action data-danger @click="menu = false;deleting = true">
          <Trash2 :size="20" />{{ t('androidMobile.deletePlaylist') }}
        </button>
      </div>
    </AndroidMobileActionSheet>
    <UiModal :open="editing" size="sheet" @close="editing = false">
      <form :class="$style.form" @submit.prevent="rename">
        <h2>{{ t('androidMobile.editPlaylist') }}</h2>
        <UiField id="mobile-rename-playlist" v-model="draftName" :label="t('androidMobile.name')" required :max-length="128" />
        <UiButton type="submit" variant="primary" :disabled="!draftName.trim()">
          {{ t('autoDownloadSave') }}
        </UiButton>
        <UiButton variant="ghost" @click="editing = false; deleting = true">
          {{ t('androidMobile.deletePlaylist') }}
        </UiButton>
      </form>
    </UiModal>
    <UiModal :open="deleting" size="sheet" @close="deleting = false">
      <div :class="$style.form">
        <h2>{{ t('androidMobile.deleteConfirm') }}</h2><UiButton @click="erase">
          {{ t('androidMobile.deletePlaylist') }}
        </UiButton><UiButton variant="ghost" @click="deleting = false">
          {{ t('devicePairCancel') }}
        </UiButton>
      </div>
    </UiModal>
  </section>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;
@use './mobile-browse' as browse;

.page {
  display: grid;
  gap: 14px;
}

.hero {
  @include browse.panel;

  display: grid;
  grid-template-columns: minmax(0,132px) minmax(0,1fr);
  gap: 16px 14px;
  align-items: center;
}

.artwork {
  display: grid;
  place-items: center;
  align-self: start;
  border-radius: 16px;
}

.heading {
  display: grid;
  min-inline-size: 0;
  gap: 4px;
}

.heading h2 {
  margin: 0;
  overflow-wrap: anywhere;

  @include type.text-heading(title);
}

.heading span, .text span {
  color: var(--color-text-secondary);

  @include type.text-style(secondary);
}

.heading span.owner {
  color: var(--color-accent);

  @include type.text-style(action);
  @include type.text-weight(bold);
}

.actions {
  @include browse.collection-buttons;
}

.panel {
  @include browse.panel(6px);

  display: grid;
  gap: 0;
}

.panel h2 {
  margin: 6px 11px;

  @include type.text-heading(section);
}

.panel > p {
  margin-inline: 11px;
}

.row {
  display: flex;
  align-items: center;
  min-block-size: 58px;
  min-inline-size: 0;
  border: 1px solid transparent;
  border-radius: 12px;
  padding-inline-start: 4px;
}

.current {
  background: var(--color-hover);
  border-color: var(--glass-border);
}

.current strong {
  color: var(--color-accent);
}

.track {
  display: flex;
  align-items: center;
  flex: 1;
  min-inline-size: 0;
  min-block-size: 56px;
  background: transparent;
  border: 0;
  padding: 6px 0;
  color: inherit;

  @include type.text-inherit;
  @include type.text-align-start;
}

.icon {
  display: grid;
  place-items: center;
  flex: 0 0 44px;

  --mobile-cover-radius: 8px;
}

.text {
  display: grid;
  min-inline-size: 0;
  gap: 2px;
  margin-inline-start: 12px;
}

.text strong, .text span {
  white-space: nowrap;
  overflow: hidden;
  text-overflow: ellipsis;
}

.text strong {
  @include type.text-style(action);
  @include type.text-weight(bold);
}

.format {
  color: var(--color-text-secondary);
  margin-inline-start: 8px;
  flex: none;

  @include type.text-style(secondary);
  @include type.text-weight(bold);
}

.liked {
  flex: none;
  color: var(--color-accent);
  margin-inline-start: 8px;
}

.row > button:last-child {
  min-inline-size: 48px;
  min-block-size: 48px;
  border-radius: 50%;
  margin-inline-start: 4px;
}

.form {
  display: grid;
  gap: var(--space-md);
}

@media (width <= 345px) {
  .hero {
    grid-template-columns: minmax(0,104px) minmax(0,1fr);
    gap: 12px;
  }

  .heading h2 {
    @include type.text-heading(section);
  }

  .actions > button:first-child {
    padding-inline: 10px;
  }
}
</style>
