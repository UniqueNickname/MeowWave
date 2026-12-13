<script setup lang="ts">
import type { PlaybackTrack } from '../../../entities/playback-queue'
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { CatalogDestination, CatalogTrack, CollectionListeningContext, DiscoveryDestination, Playlist } from '../../../shared/platform'
import type { ListeningCollectionView } from '../../../shared/platform/listening'
import type { RecommendationItem, RecommendationSeed } from '../../../shared/platform/recommendations'
import type { ThematicCollection } from '../model/thematicCollections'
import { computed, onScopeDispose, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { CatalogMediaCard } from '../../../entities/catalog-entry'
import { collectionListeningContext, isNativeApp, readCatalogPage } from '../../../shared/platform'
import { readRecommendationItems } from '../../../shared/platform/recommendations'
import { notify, UiButton, UiCollectionActions, UiMediaGrid, UiMediaSlider, UiSkeleton } from '../../../shared/ui'
import { interleaveRadioStations } from '../model/homeStations'
import { thematicTitleKey } from '../model/thematicCollections'
import { recommendationTracks } from '../model/tracks'
import { useRecommendationHome } from '../model/useRecommendationHome'
import CollectionHistoryShelf from './CollectionHistoryShelf.vue'
import DailyMixCard from './DailyMixCard.vue'
import RadioStationCard from './RadioStationCard.vue'
import RecommendationMix from './RecommendationMix.vue'
import ThematicCard from './ThematicCard.vue'

const props = defineProps<{
  visible: boolean
  profile: string
  username?: string
  playlistArtwork?: (id: string) => string | null
  sourcePlayback: boolean
  offline?: boolean
  busy: boolean
  downloaded: ReadonlySet<string>
  activeRecording?: string
  playing?: boolean
  likeState: (track: CatalogTrack) => CatalogTrack['like']
}>()
const emit = defineEmits<{
  play: [tracks: PlaybackTrack[], index: number, shuffled?: boolean, context?: CollectionListeningContext]
  radio: [kind: RecommendationSeed, id: string, title?: string, navigate?: boolean]
  playlist: [playlist: Playlist]
  history: [view: ListeningCollectionView]
  open: [destination: CatalogDestination | DiscoveryDestination]
  like: [track: CatalogTrack]
  download: [track: CatalogTrack]
}>()
const { t, locale } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const native = isNativeApp()
const { daily, weekly, mix, releases, stations, thematic, stationsCached, mixCached, loading } = useRecommendationHome(
  () => props.visible && native ? props.profile : undefined,
  () => props.sourcePlayback && !props.offline,
)
const detail = ref<'mix' | 'weekly' | 'thematic'>()
const selectedTheme = ref<ThematicCollection>()
const releaseFeed = ref<RecommendationItem[]>([])
const cursor = ref<string>()
const loadingReleases = ref(false)
const fetchingTracks = ref(false)
let request = 0
const homeStations = computed(() => interleaveRadioStations(stations.value))
const mixOffline = computed(() => Boolean(props.offline || mixCached.value))
const radioAvailable = computed(() => props.sourcePlayback && !props.offline && !stationsCached.value)
const mixTracks = computed(() => recommendationTracks(mix.value))
const playableMix = computed(() => mixTracks.value.filter(track => track.kind === 'catalog'
  && (!mixOffline.value || props.downloaded.has(track.recording.id))))
const recordings = computed(() => mixTracks.value.flatMap(track => track.kind === 'catalog' ? [track.recording] : []))
const weeklyReleases = computed(() => releases.value.flatMap(item => item.release ? [item.release] : []).slice(0, 10))
const themeTracks = computed(() => recommendationTracks(selectedTheme.value?.items ?? []))
const themeRecordings = computed(() => themeTracks.value.flatMap(track => track.kind === 'catalog' ? [track.recording] : []))
const themeOffline = computed(() => Boolean(props.offline || selectedTheme.value?.cached))
const playableTheme = computed(() => themeTracks.value.filter(track => track.kind === 'catalog' && (!themeOffline.value || props.downloaded.has(track.recording.id))))
const fullReleases = computed(() => releaseFeed.value.flatMap(item => item.release ? [item.release] : []))

function reset() {
  request++
  detail.value = undefined
  selectedTheme.value = undefined
  releaseFeed.value = []
  cursor.value = undefined
  loadingReleases.value = false
  fetchingTracks.value = false
}
watch([() => props.visible, () => props.profile], reset)
onScopeDispose(reset)

function openTheme(theme: ThematicCollection) {
  selectedTheme.value = theme
  detail.value = 'thematic'
}

function playTheme(shuffled = false) {
  if (playableTheme.value.length) emit('play', playableTheme.value, 0, shuffled, collectionListeningContext('thematic', selectedTheme.value?.collection.id))
}

function playMix(shuffled = false) {
  if (playableMix.value.length) emit('play', playableMix.value, 0, shuffled, collectionListeningContext('mix', daily.value?.id))
}

async function loadReleases(first = false) {
  const collection = weekly.value
  if (!collection || loadingReleases.value || (!first && !cursor.value)) return
  const token = request
  loadingReleases.value = true
  try {
    const page = await readRecommendationItems(collection.id, false, first ? undefined : cursor.value)
    if (token !== request) return
    releaseFeed.value = first ? page.items : [...releaseFeed.value, ...page.items]
    cursor.value = page.next_cursor ?? undefined
  } catch {
    if (token === request) notify.error(t('recommendationLoadError'))
  } finally {
    if (token === request) loadingReleases.value = false
  }
}

function showWeekly() {
  detail.value = 'weekly'
  void loadReleases(true)
}

async function playReleases() {
  const collection = weekly.value
  if (!collection || fetchingTracks.value) return
  fetchingTracks.value = true
  const token = request
  const seen = new Set<string>()
  const tracks: PlaybackTrack[] = []
  try {
    let feedCursor: string | undefined
    do {
      const feed = await readRecommendationItems(collection.id, false, feedCursor)
      if (token !== request) return
      for (const { release } of feed.items) {
        if (!release) continue
        let next: string | null = null
        const releaseTracks: CatalogTrack[] = []
        do {
          const page = await readCatalogPage({ kind: 'release', id: release.id, title: release.title }, next)
          if (token !== request) return
          for (const item of page.items) {
            if (item.kind === 'recording' && (!(props.offline || feed.cached || page.cached) || props.downloaded.has(item.recording.id))) {
              releaseTracks.push(item.recording)
            }
          }
          next = page.next_cursor
        } while (next)
        releaseTracks.sort((a, b) => (a.disc ?? 0) - (b.disc ?? 0) || (a.position ?? 0) - (b.position ?? 0))
        for (const recording of releaseTracks) {
          if (seen.has(recording.id)) continue
          seen.add(recording.id)
          tracks.push({ kind: 'catalog', recording, searchUnregistered: true })
        }
      }
      feedCursor = feed.next_cursor
    } while (feedCursor)
  } catch {
    if (token === request && !tracks.length) notify.error(t('recommendationLoadError'))
  } finally {
    if (token === request) fetchingTracks.value = false
  }
  if (token === request && tracks.length) emit('play', tracks, 0, false, collectionListeningContext('weekly', collection.id))
}
</script>

<template>
  <template v-if="visible && native && detail === 'mix'">
    <UiButton variant="ghost" @click="reset">{{ t('recommendationBack') }}</UiButton>
    <h2>{{ t('recommendationDailyMix') }}</h2>
    <p v-if="daily">
      <time :datetime="daily.published_at">{{ new Date(daily.published_at).toLocaleDateString(locale, { dateStyle: 'medium' }) }}</time>
      · {{ t('recommendationTrackCount', { count: recordings.length }) }}
    </p>
    <p v-if="mixOffline">{{ t('catalogCached') }}</p>
    <UiCollectionActions :playable="sourcePlayback && playableMix.length > 0" :busy="busy" @play="playMix" />
    <RecommendationMix
      :tracks="recordings" :downloaded="downloaded" :offline="mixOffline" :enabled="sourcePlayback"
      :busy="busy" :active-recording="activeRecording" :playing="playing" :like-state="likeState"
      @play="(tracks, index) => $emit('play', tracks, index, undefined, collectionListeningContext('mix', daily?.id))" @open="$emit('open', $event)"
      @download="$emit('download', $event)" @like="$emit('like', $event)"
    />
  </template>
  <template v-else-if="visible && native && detail === 'thematic' && selectedTheme">
    <UiButton variant="ghost" @click="reset">{{ t('recommendationBack') }}</UiButton>
    <h2>{{ t(thematicTitleKey(selectedTheme.collection)) }}</h2>
    <p>{{ t('recommendationTrackCount', { count: themeRecordings.length }) }}</p>
    <p v-if="themeOffline">{{ t('catalogCached') }}</p>
    <UiCollectionActions :playable="sourcePlayback && playableTheme.length > 0" :busy="busy" @play="playTheme" />
    <RecommendationMix
      :tracks="themeRecordings" :downloaded="downloaded" :offline="themeOffline" :enabled="sourcePlayback"
      :busy="busy" :active-recording="activeRecording" :playing="playing" :like-state="likeState"
      @play="(tracks, index) => $emit('play', tracks, index, undefined, collectionListeningContext('thematic', selectedTheme?.collection.id))" @open="$emit('open', $event)"
      @download="$emit('download', $event)" @like="$emit('like', $event)"
    />
  </template>
  <template v-else-if="visible && native && detail === 'weekly'">
    <UiButton variant="ghost" @click="reset">{{ t('recommendationBack') }}</UiButton>
    <h2 v-if="!fullReleases.length">{{ t('recommendationWeekly') }}</h2>
    <UiButton v-if="sourcePlayback && fullReleases.length" :disabled="busy || fetchingTracks" @click="playReleases">
      {{ t('recommendationPlayAll') }}
    </UiButton>
    <UiSkeleton v-if="loadingReleases && !fullReleases.length" />
    <UiMediaGrid v-else-if="fullReleases.length" :title="t('recommendationWeekly')" :count="fullReleases.length">
      <CatalogMediaCard v-for="release in fullReleases" :key="release.id" :entry="{ kind: 'release', release }" release-date @open="$emit('open', $event)" />
    </UiMediaGrid>
    <p v-else>{{ t('recommendationEmptyWeekly') }}</p>
    <UiButton v-if="cursor" variant="ghost" :disabled="loadingReleases" @click="loadReleases()">{{ t('recommendationMore') }}</UiButton>
  </template>
  <template v-else>
    <section v-if="visible && native && (loading || daily)" :class="$style.mix" :aria-busy="loading">
      <UiSkeleton v-if="loading && !daily" />
      <DailyMixCard v-else-if="daily" :collection="daily" :tracks="recordings" @open="detail = 'mix'" />
    </section>
    <template v-if="visible && native">
      <CollectionHistoryShelf
        view="collections" :profile="profile" :username="username" :playlist-artwork="playlistArtwork"
        :offline="offline" :source-playback="sourcePlayback" :busy="busy" :downloaded="downloaded"
        @open="$emit('open', $event)" @playlist="$emit('playlist', $event)" @show-all="$emit('history', $event)"
        @radio="(kind, id, title, navigate) => $emit('radio', kind, id, title, navigate)"
        @play="(tracks, index, shuffled, context) => $emit('play', tracks, index, shuffled, context)"
      />
      <slot name="library" />
      <UiMediaSlider :title="t('recommendationWeekly')" :previous-label="t('carouselPrevious')" :next-label="t('carouselNext')">
        <template #header-actions>
          <UiButton v-if="weekly" variant="ghost" @click="showWeekly">{{ t('recommendationShowAll') }}</UiButton>
        </template>
        <UiSkeleton v-if="loading && !weeklyReleases.length" shape="square" />
        <CatalogMediaCard v-for="release in weeklyReleases" :key="release.id" :entry="{ kind: 'release', release }" release-date @open="$emit('open', $event)" />
        <p v-if="!loading && !weeklyReleases.length">{{ t('recommendationEmptyWeekly') }}</p>
      </UiMediaSlider>
      <UiMediaSlider v-if="loading || homeStations.length" :title="t('recommendationStations')" :previous-label="t('carouselPrevious')" :next-label="t('carouselNext')">
        <UiSkeleton v-if="loading && !homeStations.length" shape="square" />
        <RadioStationCard
          v-for="station in homeStations" :key="station.id" :station="station" :enabled="radioAvailable"
          @play="$emit('radio', station.seed_kind, station.seed_id, station.title)"
        />
      </UiMediaSlider>
      <CollectionHistoryShelf
        view="frequent" :profile="profile" :username="username" :playlist-artwork="playlistArtwork"
        :offline="offline" :source-playback="sourcePlayback" :busy="busy" :downloaded="downloaded"
        @open="$emit('open', $event)" @playlist="$emit('playlist', $event)" @show-all="$emit('history', $event)"
        @radio="(kind, id, title, navigate) => $emit('radio', kind, id, title, navigate)"
        @play="(tracks, index, shuffled, context) => $emit('play', tracks, index, shuffled, context)"
      />
      <UiMediaSlider v-if="thematic.length" :title="t('recommendationThematic')" :previous-label="t('carouselPrevious')" :next-label="t('carouselNext')">
        <ThematicCard v-for="theme in thematic" :key="theme.collection.id" :theme="theme" @open="openTheme(theme)" />
      </UiMediaSlider>
    </template>
    <slot />
  </template>
</template>

<style module lang="scss">
.mix {
  padding: var(--space-md);
  margin-block-end: var(--space-sm);
}
</style>
