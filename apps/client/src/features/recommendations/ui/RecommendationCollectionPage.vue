<script setup lang="ts">
import type { PlaybackTrack } from '../../../entities/playback-queue'
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { CatalogDestination, CatalogTrack, CollectionListeningContext, DiscoveryDestination, Playlist } from '../../../shared/platform'
import type { CollectionSnapshot, SnapshotKind } from '../model/collectionSnapshot'
import { Ellipsis } from '@lucide/vue'
import { computed, nextTick, onScopeDispose, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { CatalogMediaCard } from '../../../entities/catalog-entry'
import { collectionListeningContext } from '../../../shared/platform'
import { saveRecommendationPlaylist } from '../../../shared/platform/recommendations'
import { notify, UiButton, UiCollectionActions, UiCollectionHeader, UiField, UiIconButton, UiMediaGrid, UiSkeleton } from '../../../shared/ui'
import { useAlbumDownloadQueue } from '../../discover-music'
import { CollectionDownloadButton } from '../../manage-downloads'
import { readCollectionSnapshot, weeklyRecordings } from '../model/collectionSnapshot'
import { mixArtists, mixCounts } from '../model/dailyMixSummary'
import { thematicArtwork } from '../model/thematicArtwork'
import { thematicTitleKey } from '../model/thematicCollections'
import { recommendationTracks } from '../model/tracks'
import RecommendationCollage from './RecommendationCollage.vue'
import RecommendationMix from './RecommendationMix.vue'

const props = defineProps<{
  id: string
  kind: SnapshotKind
  offline?: boolean
  sourcePlayback: boolean
  busy: boolean
  downloaded: ReadonlySet<string>
  pending?: ReadonlySet<string>
  activeRecording?: string
  playing?: boolean
  likeState: (track: CatalogTrack) => CatalogTrack['like']
}>()
const emit = defineEmits<{
  play: [tracks: PlaybackTrack[], index: number, shuffled?: boolean, context?: CollectionListeningContext]
  open: [destination: CatalogDestination | DiscoveryDestination]
  saved: [playlist: Playlist]
  like: [track: CatalogTrack]
  download: [track: CatalogTrack]
}>()
const { t, locale } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const queue = useAlbumDownloadQueue()
const snapshot = ref<CollectionSnapshot>()
const loading = ref(false)
const failed = ref(false)
const preparing = ref(false)
const saving = ref(false)
const saved = ref<Playlist>()
const saveOpen = ref(false)
const saveTitle = ref('')
const saveDialog = ref<HTMLDialogElement>()
const saveTrigger = ref<InstanceType<typeof UiIconButton>>()
const visibleReleases = ref(50)
let disposed = false
let operation: { id: string; title: string } | undefined
onScopeDispose(() => { disposed = true })
const current = () => !disposed
const cached = computed(() => Boolean(props.offline))
const title = computed(() => t(props.kind === 'daily_mix' ? 'recommendationDailyMix'
  : props.kind === 'weekly_releases' ? 'recommendationWeekly'
    : snapshot.value?.collection ? thematicTitleKey(snapshot.value.collection) : 'recommendationThematic'))
const heading = computed(() => {
  const collection = snapshot.value?.collection
  if (props.kind !== 'daily_mix' || !collection) return title.value
  const day = new Date(`${collection.slot}T00:00:00Z`)
  return Number.isNaN(day.getTime()) ? title.value : t('recommendationMixDay', {
    day: day.toLocaleDateString(locale.value, { weekday: 'long', timeZone: 'UTC' }),
  })
})
const recordings = computed(() => recommendationTracks(snapshot.value?.items ?? []).flatMap(track => track.kind === 'catalog' ? [track.recording] : []))
const releases = computed(() => {
  const seen = new Set<string>()
  return (snapshot.value?.items ?? []).flatMap(({ release }) => {
    if (!release || seen.has(release.id)) return []
    seen.add(release.id)
    return [release]
  })
})
const playable = computed(() => recordings.value.filter(track => !cached.value || props.downloaded.has(track.id)))
const entries = computed(() => recordings.value.map(track => ({ kind: 'catalog' as const, track, album: track.metadata?.album_title })))
const downloadedCount = computed(() => recordings.value.filter(track => props.downloaded.has(track.id)).length)
const complete = computed(() => recordings.value.length > 0 && downloadedCount.value === recordings.value.length)
const context = computed(() => collectionListeningContext(props.kind === 'daily_mix' ? 'mix' : props.kind === 'weekly_releases' ? 'weekly' : 'thematic', props.id))
const artwork = computed(() => props.kind === 'thematic' && snapshot.value?.collection
  ? thematicArtwork(snapshot.value.collection.template_id ?? props.id) : undefined)
const subtitle = computed(() => {
  if (!snapshot.value) return ''
  const collection = snapshot.value.collection
  const date = collection?.published_at
  if (props.kind === 'weekly_releases') return t('recommendationWeeklyDescription')
  if (props.kind === 'daily_mix') {
    const names = mixArtists(recordings.value)
    const first = names.slice(0, 3).join(', ')
    const artists = names.length > 3 ? t('recommendationMixArtists', { artists: first }) : first
    const counts = collection && mixCounts(collection, recordings.value.length)
    return [artists, counts ? t('recommendationMixCounts', { familiar: counts.familiar, fresh: counts.fresh }) : ''].filter(Boolean).join(' · ')
  }
  return date ? new Date(date).toLocaleDateString(locale.value, { dateStyle: 'medium' }) : ''
})
const details = computed(() => {
  if (!snapshot.value) return ''
  if (props.kind === 'weekly_releases') return t('recommendationReleaseCount', { count: releases.value.length })
  const count = t('recommendationTrackCount', { count: recordings.value.length })
  const minutes = recordings.value.every(track => typeof track.duration_ms === 'number')
    ? Math.ceil(recordings.value.reduce((sum, track) => sum + (track.duration_ms ?? 0), 0) / 60_000) : 0
  const duration = minutes >= 60 ? t('collectionDuration', { hours: Math.floor(minutes / 60), minutes: minutes % 60 })
    : minutes ? t('recommendationDuration', { minutes }) : ''
  return [count, duration].filter(Boolean).join(' · ')
})

async function load() {
  if (loading.value) return
  loading.value = true
  failed.value = false
  try {
    const value = await readCollectionSnapshot(props.id, current)
    if (!current() || !value) return
    if (value.collection && value.collection.kind !== props.kind) throw new Error('Unexpected collection kind')
    snapshot.value = value
  } catch {
    if (current()) failed.value = true
  } finally {
    if (current()) loading.value = false
  }
}
void load()

async function play(shuffled = false) {
  if (!snapshot.value || preparing.value || props.busy) return
  if (props.kind !== 'weekly_releases') {
    if (playable.value.length) emit('play', playable.value.map(recording => ({ kind: 'catalog', recording, searchUnregistered: true })), 0, shuffled, context.value)
    return
  }
  preparing.value = true
  try {
    const tracks = await weeklyRecordings(snapshot.value.items, current, cached.value, props.downloaded)
    if (!current()) return
    if (tracks.length) emit('play', tracks.map(recording => ({ kind: 'catalog', recording, searchUnregistered: true })), 0, shuffled, context.value)
    else notify.error(t('historyNoPlayable'))
  } catch {
    if (current()) notify.error(t('recommendationLoadError'))
  } finally {
    if (current()) preparing.value = false
  }
}

function downloadAll() {
  if (!queue || cached.value || complete.value || queue.active(`snapshot:${props.id}`) || !entries.value.length) return
  void queue.enqueuePages(entries.value, null, async () => ({ entries: [], next: null }), () => notify.error(t('recommendationLoadError')), { id: `snapshot:${props.id}`, title: title.value })
}

async function showSave() {
  saveTitle.value = operation?.title ?? title.value
  saveOpen.value = true
  await nextTick()
  saveDialog.value?.showModal?.()
}

function closeSave() {
  if (saving.value) return
  saveDialog.value?.close?.()
  saveOpen.value = false
  void nextTick(() => saveTrigger.value?.$el?.focus())
}

async function save() {
  if (!snapshot.value || cached.value || saving.value || saved.value || !recordings.value.length || props.kind === 'weekly_releases') return
  const label = saveTitle.value.trim()
  if (!label) return
  if (operation?.title !== label) operation = { id: crypto.randomUUID(), title: label }
  saving.value = true
  try {
    const playlist = await saveRecommendationPlaylist(props.id, operation.title, operation.id)
    if (!current()) return
    saved.value = playlist
    emit('saved', playlist)
    notify.success(t('recommendationPlaylistSaved'))
  } catch {
    if (current()) notify.error(t('recommendationLoadError'))
  } finally {
    if (current()) saving.value = false
  }
}
</script>

<template>
  <UiCollectionHeader featured :collage="kind !== 'thematic'" :artwork="artwork" :label="t(kind === 'daily_mix' ? 'recommendationDailyMix' : kind === 'weekly_releases' ? 'recommendationWeekly' : 'recommendationThematic')" :subtitle="subtitle">
    <h1 id="workspace-heading" tabindex="-1">
      {{ heading }}
    </h1>
    <template v-if="kind !== 'thematic'" #fallback>
      <RecommendationCollage :tracks="recordings" :releases="kind === 'weekly_releases' ? releases : undefined" :seed="id" />
    </template>
    <template v-if="details" #details>
      {{ details }}
    </template>
  </UiCollectionHeader>
  <UiSkeleton v-if="loading" />
  <template v-else-if="failed">
    <p role="alert">{{ t('recommendationLoadError') }}</p>
    <UiButton variant="ghost" @click="load">{{ t('authRetry') }}</UiButton>
  </template>
  <template v-else-if="snapshot">
    <p v-if="cached">{{ t('catalogCached') }}</p>
    <UiCollectionActions
      :playable="sourcePlayback && (kind === 'weekly_releases' ? releases.length > 0 : playable.length > 0)"
      :busy="busy || preparing" @play="play"
    >
      <template v-if="kind !== 'weekly_releases' && recordings.length">
        <CollectionDownloadButton
          v-if="sourcePlayback && queue" :title="title" :complete="complete"
          :active="queue.active(`snapshot:${id}`)" :disabled="cached"
          @download="downloadAll" @cancel="queue.cancelCollection(`snapshot:${id}`)"
        />
        <span v-if="downloadedCount" role="status">{{ complete ? t('playlistDownloadComplete') : t('albumDownloadProgress', { count: downloadedCount, total: recordings.length }) }}</span>
        <UiIconButton ref="saveTrigger" :label="t('recommendationSavePlaylist')" :disabled="cached || saving || Boolean(saved)" @click="showSave">
          <Ellipsis :size="22" aria-hidden="true" />
        </UiIconButton>
      </template>
    </UiCollectionActions>
    <dialog v-if="saveOpen" ref="saveDialog" :class="$style.dialog" :aria-label="t('recommendationSavePlaylist')" @cancel.prevent="closeSave">
      <form :class="$style.form" @submit.prevent="save">
        <h2>{{ t('recommendationSavePlaylist') }}</h2>
        <UiField id="recommendation-playlist-name" v-model="saveTitle" :label="t('playlistName')" :max-length="200" :disabled="saving || Boolean(operation)" required />
        <div :class="$style.actions">
          <UiButton type="submit" :disabled="saving || !saveTitle.trim()">{{ t('playlistSave') }}</UiButton>
          <UiButton variant="ghost" :disabled="saving" @click="closeSave">{{ t('playlistCancel') }}</UiButton>
        </div>
      </form>
    </dialog>
    <template v-if="kind === 'weekly_releases'">
      <UiMediaGrid v-if="releases.length" :title="title" :count="releases.length">
        <CatalogMediaCard v-for="release in releases.slice(0, visibleReleases)" :key="release.id" :entry="{ kind: 'release', release }" release-date @open="$emit('open', $event)" />
      </UiMediaGrid>
      <p v-else>{{ t('recommendationEmptyWeekly') }}</p>
      <UiButton v-if="visibleReleases < releases.length" variant="ghost" @click="visibleReleases += 50">{{ t('recommendationMore') }}</UiButton>
    </template>
    <RecommendationMix
      v-else-if="recordings.length" :tracks="recordings" :downloaded="downloaded" :offline="cached" :enabled="sourcePlayback"
      :busy="busy" :active-recording="activeRecording" :playing="playing" :like-state="likeState"
      @play="(tracks, index) => $emit('play', tracks, index, undefined, context)" @open="$emit('open', $event)"
      @download="$emit('download', $event)" @like="$emit('like', $event)"
    />
    <p v-else>{{ t('recommendationEmptyCollection') }}</p>
  </template>
</template>

<style module lang="scss">
.dialog {
  inline-size: min(28rem, calc(100% - 2rem));
  padding: var(--space-md);
  border: 1px solid var(--color-panel-border);
  border-radius: var(--radius-panel);
  background: var(--color-elevated);
  color: var(--color-text-primary);
}

.dialog::backdrop {
  background: rgb(0 0 0 / 60%);
}

.form {
  display: grid;
  gap: var(--space-md);
}

.actions {
  display: flex;
  flex-wrap: wrap;
  gap: var(--space-sm);
}
</style>
