<script setup lang="ts">
import type { PlaybackTrack, TrackMenuTarget } from '../../../entities/playback-queue'
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { CatalogDestination, CatalogTrack, CollectionListeningContext, DiscoveryDestination, Playlist } from '../../../shared/platform'
import type { CollectionSnapshot, SnapshotKind } from '../model/collectionSnapshot'
import { Ellipsis } from '@lucide/vue'
import { computed, nextTick, onScopeDispose, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { CatalogMediaCard } from '../../../entities/catalog-entry'
import { catalogPlaybackTracks } from '../../../entities/playback-queue'
import { collectionListeningContext } from '../../../shared/platform'
import { saveRecommendationPlaylist } from '../../../shared/platform/recommendations'
import { notify, UiButton, UiCollectionActions, UiCollectionHeader, UiField, UiIconButton, UiMediaGrid, UiModal, UiSkeleton } from '../../../shared/ui'
import { acousticPresentation } from '../model/acousticPresentation'
import { readCollectionSnapshot, weeklyRecordings } from '../model/collectionSnapshot'
import { mixArtists, mixCounts } from '../model/dailyMixSummary'
import { thematicArtwork } from '../model/thematicArtwork'
import { collectionArtworkKey, specializedTitleKey, thematicTitleKey } from '../model/thematicCollections'
import { recommendationTracks } from '../model/tracks'
import DailyMixCollage from './DailyMixCollage.vue'
import RecommendationCollage from './RecommendationCollage.vue'
import RecommendationMix from './RecommendationMix.vue'

const props = defineProps<{
  id: string
  kind: SnapshotKind
  offline?: boolean
  sourcePlayback: boolean
  busy: boolean
  downloaded: ReadonlySet<string>
  prioritizeDownloads?: (resolve: () => string[]) => void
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
}>()
defineSlots<{
  'collection-download': (props: { title: string; tracks: CatalogTrack[]; count: number; offline: boolean }) => unknown
  'track-actions': (props: { track: CatalogTrack; target: TrackMenuTarget; state?: { downloaded: boolean; pending?: boolean; disabled: boolean } }) => unknown
}>()
const { t, locale } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const snapshot = ref<CollectionSnapshot>()
const loading = ref(false)
const failed = ref(false)
const preparing = ref(false)
const saving = ref(false)
const saved = ref<Playlist>()
const saveOpen = ref(false)
const saveTitle = ref('')
const saveTrigger = ref<InstanceType<typeof UiIconButton>>()
const visibleReleases = ref(50)
let disposed = false
let operation: { id: string; title: string } | undefined
onScopeDispose(() => { disposed = true })
const current = () => !disposed
const cached = computed(() => Boolean(props.offline))
const acoustic = computed(() => acousticPresentation(t, snapshot.value?.collection, snapshot.value?.items))
const specialized = computed(() => specializedTitleKey(props.kind))
const usesThematicArtwork = computed(() => Boolean(specialized.value || props.kind === 'thematic' || props.kind === 'acoustic'))
const title = computed(() => specialized.value ? t(specialized.value) : props.kind === 'acoustic'
  ? acoustic.value.title
  : t(props.kind === 'daily_mix'  ? 'recommendationDailyMix'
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
props.prioritizeDownloads?.(() => props.sourcePlayback ? recordings.value.map(track => track.id) : [])
const playable = computed(() => recordings.value.filter(track => !cached.value || props.downloaded.has(track.id)))
const downloadedCount = computed(() => recordings.value.filter(track => props.downloaded.has(track.id)).length)
const context = computed(() => collectionListeningContext(props.kind === 'daily_mix' ? 'mix' : props.kind === 'weekly_releases' ? 'weekly' : props.kind, props.id))
const artwork = computed(() => usesThematicArtwork.value && snapshot.value?.collection
  ? thematicArtwork(collectionArtworkKey(snapshot.value.collection)) : undefined)
const subtitle = computed(() => {
  if (!snapshot.value) return ''
  const collection = snapshot.value.collection
  const date = collection?.published_at
  if (props.kind === 'weekly_releases') return t('recommendationWeeklyDescription')
  if (props.kind === 'discovery') return t('recommendationDiscoveryDescription')
  if (props.kind === 'forgotten') return t('recommendationForgottenDescription')
  if (props.kind === 'acoustic') return acoustic.value.artistPreview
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
    if (playable.value.length) emit('play', catalogPlaybackTracks(playable.value, { searchUnregistered: true }), 0, shuffled, context.value)
    return
  }
  preparing.value = true
  try {
    const tracks = await weeklyRecordings(snapshot.value.items, current, cached.value, props.downloaded)
    if (!current()) return
    if (tracks.length) emit('play', catalogPlaybackTracks(tracks, { searchUnregistered: true }), 0, shuffled, context.value)
    else notify.error(t('historyNoPlayable'))
  } catch {
    if (current()) notify.error(t('recommendationLoadError'))
  } finally {
    if (current()) preparing.value = false
  }
}

function showSave() {
  saveTitle.value = operation?.title ?? title.value
  saveOpen.value = true
}

function closeSave() {
  if (saving.value) return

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
  <UiCollectionHeader featured :collage="!usesThematicArtwork" :artwork="artwork" :label="kind === 'daily_mix' ? undefined : t(kind === 'weekly_releases' ? 'recommendationWeekly' : kind === 'acoustic' ? 'recommendationAcoustic' : specialized ? 'recommendationSpecialized' : 'recommendationThematic')" :subtitle="subtitle">
    <h1 id="workspace-heading" tabindex="-1">
      {{ heading }}
    </h1>
    <template v-if="!usesThematicArtwork" #fallback>
      <DailyMixCollage v-if="kind === 'daily_mix'" :id="id" :collection="snapshot?.collection" :tracks="recordings" />
      <RecommendationCollage v-else :releases="releases" :seed="id" />
    </template>
    <template v-if="details" #details>
      {{ details }}
    </template>
  </UiCollectionHeader>
  <div :class="$style.page">
    <UiSkeleton v-if="loading" />
    <template v-else-if="failed">
      <p role="alert">
        {{ t('recommendationLoadError') }}
      </p>
      <UiButton variant="ghost" @click="load">
        {{ t('authRetry') }}
      </UiButton>
    </template>
    <template v-else-if="snapshot">
      <p v-if="cached">
        {{ t('catalogCached') }}
      </p>
      <UiCollectionActions
        :playable="sourcePlayback && (kind === 'weekly_releases' ? releases.length > 0 : playable.length > 0)"
        :busy="busy || preparing" @play="play"
      >
        <template v-if="kind !== 'weekly_releases' && recordings.length">
          <slot v-if="sourcePlayback" name="collection-download" :title="title" :tracks="recordings" :count="downloadedCount" :offline="cached" />
          <UiIconButton ref="saveTrigger" :label="t('recommendationSavePlaylist')" :disabled="cached || saving || Boolean(saved)" @click="showSave">
            <Ellipsis :size="22" aria-hidden="true" />
          </UiIconButton>
        </template>
      </UiCollectionActions>
      <UiModal :open="saveOpen" :dismissible="!saving" :aria-label="t('recommendationSavePlaylist')" @close="closeSave">
        <form :class="$style.form" @submit.prevent="save">
          <h2>{{ t('recommendationSavePlaylist') }}</h2>
          <UiField id="recommendation-playlist-name" v-model="saveTitle" :label="t('playlistName')" :max-length="200" :disabled="saving || Boolean(operation)" required />
          <div :class="$style.actions">
            <UiButton type="submit" :disabled="saving || !saveTitle.trim()">
              {{ t('playlistSave') }}
            </UiButton>
            <UiButton variant="ghost" :disabled="saving" @click="closeSave">
              {{ t('playlistCancel') }}
            </UiButton>
          </div>
        </form>
      </UiModal>
      <template v-if="kind === 'weekly_releases'">
        <UiMediaGrid v-if="releases.length" :title="title" :count="releases.length">
          <CatalogMediaCard v-for="release in releases.slice(0, visibleReleases)" :key="release.id" :entry="{ kind: 'release', release }" release-date @open="$emit('open', $event)" />
        </UiMediaGrid>
        <p v-else>
          {{ t('recommendationEmptyWeekly') }}
        </p>
        <UiButton v-if="visibleReleases < releases.length" variant="ghost" @click="visibleReleases += 50">
          {{ t('recommendationMore') }}
        </UiButton>
      </template>
      <RecommendationMix
        v-else-if="recordings.length" :tracks="recordings" :downloaded="downloaded" :pending="pending" :offline="cached" :enabled="sourcePlayback"
        :busy="busy" :active-recording="activeRecording" :playing="playing" :like-state="likeState"
        @play="(tracks, index) => $emit('play', tracks, index, undefined, context)" @open="$emit('open', $event)"
        @like="$emit('like', $event)"
      >
        <template #track-actions="row">
          <slot name="track-actions" v-bind="row" />
        </template>
      </RecommendationMix>
      <p v-else>
        {{ t('recommendationEmptyCollection') }}
      </p>
    </template>
  </div>
</template>

<style module lang="scss">
.page {
  min-inline-size: 0;
  padding: var(--space-md);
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
