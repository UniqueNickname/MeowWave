<script setup lang="ts">
import type { PlaybackTrack } from '../../../entities/playback-queue'
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { CatalogTrack, CatalogView, CollectionListeningContext, Playlist } from '../../../shared/platform'
import type { ListeningCollectionView } from '../../../shared/platform/listening'
import type { RecommendationCollection, RecommendationSeed } from '../../../shared/platform/recommendations'
import type { ThematicCollection } from '../model/thematicCollections'
import { computed, onActivated, onDeactivated, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { CatalogMediaCard } from '../../../entities/catalog-entry'
import { collectionListeningContext, isNativeApp } from '../../../shared/platform'
import { UiButton, UiMediaGrid, UiMediaSlider, UiSkeleton } from '../../../shared/ui'
import { distinctRadioStations, interleaveRadioStations } from '../model/homeStations'
import { recommendationTracks } from '../model/tracks'
import { useRecommendationHome, weeklyHomeLimit } from '../model/useRecommendationHome'
import { weeklyReleaseCards } from '../model/weeklyReleaseCards'
import CollectionHistoryShelf from './CollectionHistoryShelf.vue'
import DailyMixCard from './DailyMixCard.vue'
import RadioStationCard from './RadioStationCard.vue'
import ThematicCard from './ThematicCard.vue'

const props = defineProps<{
  visible: boolean
  thematicOnly?: boolean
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
  collection: [collection: RecommendationCollection]
  daily: [cachedId: string]
  allRadio: []
  wave: []
  open: [destination: CatalogView]
  like: [track: CatalogTrack]
  download: [track: CatalogTrack]
}>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const native = isNativeApp()
const foreground = ref(true)
onActivated(() => { foreground.value = true })
onDeactivated(() => { foreground.value = false })
const { daily, weekly, mix, releases, stations, thematic, acoustic, discovery, forgotten, stationsCached, weeklyHasMore, stationsHaveNextPage, loading } = useRecommendationHome(
  () => props.visible && native ? props.profile : undefined,
  () => foreground.value && !props.offline,
)
const homeStations = computed(() => interleaveRadioStations(stations.value))
const radioAvailable = computed(() => props.sourcePlayback && !props.offline && !stationsCached.value)
const recordings = computed(() => recommendationTracks(mix.value).flatMap(track => track.kind === 'catalog' ? [track.recording] : []))
const weeklyReleases = computed(() => weeklyReleaseCards(releases.value).slice(0, weeklyHomeLimit))
const radioHasMore = computed(() => distinctRadioStations(stations.value).length > homeStations.value.length || stationsHaveNextPage.value)
function playTheme(theme: ThematicCollection) {
  const tracks = recommendationTracks(theme.items).filter(track => track.kind === 'catalog'
    && (!(props.offline) || props.downloaded.has(track.recording.id)))
  if (tracks.length && !props.busy) emit('play', tracks, 0, false, collectionListeningContext(theme.collection.kind === 'daily_mix' ? 'mix' : theme.collection.kind === 'weekly_releases' ? 'weekly' : theme.collection.kind, theme.collection.id))
}

function canPlayTheme(theme: ThematicCollection) {
  return props.sourcePlayback && !props.busy && recommendationTracks(theme.items).some(track => track.kind === 'catalog'
    && (!(props.offline) || props.downloaded.has(track.recording.id)))
}
</script>

<template>
  <div v-if="thematicOnly" :class="$style.shelf">
    <UiMediaGrid v-if="thematic.length" :title="t('recommendationThematic')" :count="thematic.length">
      <ThematicCard v-for="theme in thematic" :key="theme.collection.id" :theme="theme" :playable="canPlayTheme(theme)" @open="$emit('collection', theme.collection)" @play="playTheme(theme)" />
    </UiMediaGrid>
    <UiSkeleton v-else-if="loading" />
    <p v-else>
      {{ t('recommendationEmptyCollection') }}
    </p>
  </div>
  <div v-show="!thematicOnly">
    <div v-if="visible && native && sourcePlayback && !offline" :class="$style.wave">
      <UiButton @click="$emit('wave')">
        {{ t('recommendationWave') }}
      </UiButton>
    </div>
    <section v-if="visible && native && (loading || daily)" :class="$style.mix" :aria-busy="loading">
      <UiSkeleton v-if="loading && !daily" />
      <DailyMixCard v-else-if="daily" :collection="daily" :tracks="recordings" @open="$emit('daily', daily.id)" />
    </section>
    <template v-if="visible && native">
      <CollectionHistoryShelf
        :class="$style.shelf" view="collections" :profile="profile" :username="username" :playlist-artwork="playlistArtwork"
        :offline="offline" :source-playback="sourcePlayback" :busy="busy" :downloaded="downloaded"
        @open="$emit('open', $event)" @playlist="$emit('playlist', $event)" @collection="$emit('collection', $event)" @show-all="$emit('history', $event)"
        @radio="(kind, id, title, navigate) => $emit('radio', kind, id, title, navigate)"
        @play="(tracks, index, shuffled, context) => $emit('play', tracks, index, shuffled, context)"
      />
      <slot name="library" />
      <UiMediaSlider v-if="loading || weekly || weeklyReleases.length" :class="$style.shelf" :title="t('recommendationWeekly')" :previous-label="t('carouselPrevious')" :next-label="t('carouselNext')">
        <template #header-actions>
          <UiButton v-if="weekly && weeklyHasMore" variant="ghost" @click="$emit('collection', weekly)">
            {{ t('recommendationShowAll') }}
          </UiButton>
        </template>
        <UiSkeleton v-if="loading && !weeklyReleases.length" shape="square" />
        <p v-else-if="!weeklyReleases.length">
          {{ t('recommendationEmptyWeekly') }}
        </p>
        <CatalogMediaCard v-for="release in weeklyReleases" :key="release.id" :entry="{ kind: 'release', release }" release-date @open="$emit('open', $event)" />
      </UiMediaSlider>
      <UiMediaSlider v-if="loading || homeStations.length" :class="$style.shelf" :title="t('recommendationStations')" :previous-label="t('carouselPrevious')" :next-label="t('carouselNext')">
        <template #header-actions>
          <UiButton v-if="homeStations.length && radioHasMore" variant="ghost" @click="$emit('allRadio')">
            {{ t('recommendationShowAll') }}
          </UiButton>
        </template>
        <UiSkeleton v-if="loading && !homeStations.length" shape="square" />
        <RadioStationCard
          v-for="station in homeStations" :key="station.id" :station="station" :enabled="radioAvailable || Boolean(props.sourcePlayback && station.offline_playable)"
          separate-open @open="$emit('radio', station.seed_kind, station.seed_id, station.title)"
          @play="$emit('radio', station.seed_kind, station.seed_id, station.title, false)"
        />
      </UiMediaSlider>
      <CollectionHistoryShelf
        :class="$style.shelf" view="frequent" :profile="profile" :username="username" :playlist-artwork="playlistArtwork"
        :offline="offline" :source-playback="sourcePlayback" :busy="busy" :downloaded="downloaded"
        @open="$emit('open', $event)" @playlist="$emit('playlist', $event)" @collection="$emit('collection', $event)" @show-all="$emit('history', $event)"
        @radio="(kind, id, title, navigate) => $emit('radio', kind, id, title, navigate)"
        @play="(tracks, index, shuffled, context) => $emit('play', tracks, index, shuffled, context)"
      />
      <UiMediaSlider v-if="acoustic.length" :class="$style.shelf" :title="t('recommendationAcoustic')" :previous-label="t('carouselPrevious')" :next-label="t('carouselNext')">
        <ThematicCard v-for="entry in acoustic" :key="entry.collection.series_id ?? entry.collection.id" :theme="entry" :playable="canPlayTheme(entry)" @open="$emit('collection', entry.collection)" @play="playTheme(entry)" />
      </UiMediaSlider>
      <UiMediaSlider v-if="discovery.length || forgotten.length" :class="$style.shelf" :title="t('recommendationSpecialized')" :previous-label="t('carouselPrevious')" :next-label="t('carouselNext')">
        <ThematicCard v-for="entry in [...discovery, ...forgotten]" :key="entry.collection.kind" :theme="entry" :playable="canPlayTheme(entry)" @open="$emit('collection', entry.collection)" @play="playTheme(entry)" />
      </UiMediaSlider>
      <UiMediaSlider v-if="thematic.length" :class="$style.shelf" :title="t('recommendationThematic')" :previous-label="t('carouselPrevious')" :next-label="t('carouselNext')">
        <ThematicCard v-for="theme in thematic" :key="theme.collection.id" :theme="theme" :playable="canPlayTheme(theme)" @open="$emit('collection', theme.collection)" @play="playTheme(theme)" />
      </UiMediaSlider>
    </template>
    <slot />
  </div>
</template>

<style module lang="scss">
.shelf {
  padding-inline: var(--space-md);
}

.wave {
  padding-inline: var(--space-md);
  margin-block: var(--space-md);
}

.mix {
  padding: var(--space-md);
  margin-block-end: var(--space-sm);
}
</style>
