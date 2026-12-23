<script setup lang="ts">
import type { PlaybackTrack } from '../../../entities/playback-queue'
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { CatalogDestination, CatalogTrack, CollectionListeningContext, DiscoveryDestination, Playlist } from '../../../shared/platform'
import type { CollectionSnapshot, SnapshotKind } from '../model/collectionSnapshot'
import { Save } from '@lucide/vue'
import { computed, nextTick, onScopeDispose, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { CatalogMediaCard } from '../../../entities/catalog-entry'
import { catalogPlaybackTracks } from '../../../entities/playback-queue'
import { collectionListeningContext } from '../../../shared/platform'
import { saveRecommendationPlaylist } from '../../../shared/platform/recommendations'
import { notify, UiButton, UiCollectionActions, UiCollectionHeader, UiField, UiIconButton, UiMediaGrid, UiModal, UiSkeleton } from '../../../shared/ui'
import { acousticPresentation } from '../model/acousticPresentation'
import { readCollectionSnapshot, weeklyRecordings } from '../model/collectionSnapshot'
import { dailyMixWeekday, mixArtists, mixCounts } from '../model/dailyMixSummary'
import { thematicArtwork } from '../model/thematicArtwork'
import { collectionArtworkKey, specializedTitleKey, thematicTitleKey } from '../model/thematicCollections'
import { recommendationTracks } from '../model/tracks'
import { weeklyReleaseCards } from '../model/weeklyReleaseCards'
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
  'track-download': (props: { track: CatalogTrack; state?: { downloaded: boolean; pending?: boolean; disabled: boolean } }) => unknown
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
const saveTrigger = ref<InstanceType<typeof UiIconButton> | InstanceType<typeof UiButton>>()
const visibleReleases = ref(50)
let disposed = false
let operation: { id: string; title: string } | undefined
onScopeDispose(() => { disposed = true })
const current = () => !disposed
const cached = computed(() => Boolean(props.offline))
const desktopDaily = computed(() => props.kind === 'daily_mix' && document.documentElement.hasAttribute('data-ambient-desktop'))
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
  const day = dailyMixWeekday(collection, locale.value)
  return day ? t('recommendationMixDay', { day }) : title.value
})
const recordings = computed(() => recommendationTracks(snapshot.value?.items ?? []).flatMap(track => track.kind === 'catalog' ? [track.recording] : []))
const releases = computed(() => weeklyReleaseCards(snapshot.value?.items ?? []))
props.prioritizeDownloads?.(() => props.sourcePlayback ? recordings.value.map(track => track.id) : [])
const playable = computed(() => recordings.value.filter(track => !cached.value || props.downloaded.has(track.id)))
const downloadedCount = computed(() => recordings.value.filter(track => props.downloaded.has(track.id)).length)
const context = computed(() => collectionListeningContext(props.kind === 'daily_mix' ? 'mix' : props.kind === 'weekly_releases' ? 'weekly' : props.kind, props.id))
const artwork = computed(() => usesThematicArtwork.value && snapshot.value?.collection
  ? thematicArtwork(collectionArtworkKey(snapshot.value.collection)) : undefined)
const weekday = computed(() => {
  const day = snapshot.value?.collection && dailyMixWeekday(snapshot.value.collection, locale.value)
  return day ? day.charAt(0).toLocaleUpperCase(locale.value) + day.slice(1) : undefined
})
const counts = computed(() => snapshot.value?.collection && mixCounts(snapshot.value.collection, recordings.value.length))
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
    return desktopDaily.value ? artists : [artists, counts.value ? t('recommendationMixCounts', { familiar: counts.value.familiar, fresh: counts.value.fresh }) : ''].filter(Boolean).join(' · ')
  }
  return date ? new Date(date).toLocaleDateString(locale.value, { dateStyle: 'medium' }) : ''
})
const details = computed(() => {
  if (!snapshot.value) return ''
  if (props.kind === 'weekly_releases') return t('recommendationReleaseCount', { count: releases.value.length })
  const count = desktopDaily.value ? t('radioTrackCount', { count: recordings.value.length }, recordings.value.length) : t('recommendationTrackCount', { count: recordings.value.length })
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
  <UiCollectionHeader featured :variant="desktopDaily ? 'recommendation' : undefined" :collage="!usesThematicArtwork" :artwork="artwork" :label="desktopDaily ? weekday : kind === 'daily_mix' ? undefined : t(kind === 'weekly_releases' ? 'recommendationWeekly' : kind === 'acoustic' ? 'recommendationAcoustic' : specialized ? 'recommendationSpecialized' : 'recommendationThematic')" :subtitle="subtitle">
    <h1 id="workspace-heading" tabindex="-1" :aria-label="desktopDaily ? heading : undefined">
      {{ desktopDaily ? title : heading }}
    </h1>
    <template v-if="!usesThematicArtwork" #fallback>
      <DailyMixCollage v-if="kind === 'daily_mix'" :id="id" :collection="snapshot?.collection" :tracks="recordings" :header="desktopDaily" />
      <RecommendationCollage v-else :releases="releases" :seed="id" />
    </template>
    <template v-if="details && !desktopDaily" #details>
      {{ details }}
    </template>
    <template v-if="desktopDaily" #collection-actions>
      <div id="daily-mix-header-actions" />
    </template>
    <template v-if="desktopDaily && details" #actions>
      <div data-daily-mix-metrics :class="$style.metrics">
        <strong>{{ details }}</strong>
        <span v-if="counts">{{ t('recommendationMixCounts', { familiar: counts.familiar, fresh: counts.fresh }) }}</span>
        <span v-if="counts && recordings.length" :class="$style.progress" aria-hidden="true"><span :style="{ width: `${100 * counts.familiar / recordings.length}%` }" /></span>
      </div>
    </template>
  </UiCollectionHeader>
  <div :class="[$style.page, { [$style.desktop]: desktopDaily }]">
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
        :header-target="desktopDaily ? 'daily-mix-header-actions' : undefined" :playable="sourcePlayback && (kind === 'weekly_releases' ? releases.length > 0 : playable.length > 0)"
        :busy="busy || preparing" @play="play"
      >
        <template v-if="kind !== 'weekly_releases' && recordings.length">
          <div v-if="sourcePlayback && $slots['collection-download']" :class="[$style.download, { [$style['download-last']]: desktopDaily }]">
            <slot name="collection-download" :title="title" :tracks="recordings" :count="downloadedCount" :offline="cached" />
          </div>
          <UiButton v-if="desktopDaily" ref="saveTrigger" data-recommendation-save variant="soft" :disabled="cached || saving || Boolean(saved)" @click="showSave">
            <Save :size="20" aria-hidden="true" /> {{ t('recommendationSavePlaylist') }}
          </UiButton>
          <UiIconButton v-else ref="saveTrigger" :label="t('recommendationSavePlaylist')" :disabled="cached || saving || Boolean(saved)" @click="showSave">
            <Save :size="20" aria-hidden="true" />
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
        v-else-if="recordings.length" :artist-column="desktopDaily" :tracks="recordings" :downloaded="downloaded" :pending="pending" :offline="cached" :enabled="sourcePlayback"
        :busy="busy" :active-recording="activeRecording" :playing="playing" :like-state="likeState"
        @play="(tracks, index) => $emit('play', tracks, index, undefined, context)" @open="$emit('open', $event)"
        @like="$emit('like', $event)"
      >
        <template #track-download="row">
          <slot name="track-download" v-bind="row" />
        </template>
      </RecommendationMix>
      <p v-else>
        {{ t('recommendationEmptyCollection') }}
      </p>
    </template>
  </div>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;
@use 'recommendation-list' as recommendation;

.download {
  display: contents;
}

.download-last {
  display: flex;
  order: 1;
}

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

@media (width > 46rem) {
  .page.desktop {
    @include recommendation.panel;
  }

  .metrics {
    display: grid;
    gap: 16px;
    inline-size: 294px;
    max-inline-size: 100%;
    margin-inline-end: 30px;
    margin-block-start: 22px;
  }

  .metrics strong {
    @include type.text-style(section);
    @include type.text-weight(extra-bold);
  }

  .metrics > span {
    color: var(--color-text-secondary);
  }

  .progress {
    display: block;
    block-size: 6px;
    margin-block-start: 12px;
    border-radius: 3px;
    overflow: hidden;
    background: var(--color-field);
  }

  .progress span {
    display: block;
    block-size: 100%;
    border-radius: 3px;
    background: var(--color-accent);
  }
}

@media (width <= 77rem) {
  .metrics {
    inline-size: min(294px, 100%);
    margin-inline-end: 0;
    margin-block-start: 0;
  }
}
</style>
