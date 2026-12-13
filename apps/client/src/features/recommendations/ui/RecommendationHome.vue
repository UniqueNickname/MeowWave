<script setup lang="ts">
import type { PlaybackTrack } from '../../../entities/playback-queue'
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { CatalogDestination, CatalogTrack, CollectionListeningContext, DiscoveryDestination, Playlist } from '../../../shared/platform'
import type { ListeningCollectionView } from '../../../shared/platform/listening'
import type { RecommendationCollection, RecommendationSeed } from '../../../shared/platform/recommendations'
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { CatalogMediaCard } from '../../../entities/catalog-entry'
import { isNativeApp } from '../../../shared/platform'
import { UiButton, UiMediaSlider, UiSkeleton } from '../../../shared/ui'
import { interleaveRadioStations } from '../model/homeStations'
import { recommendationTracks } from '../model/tracks'
import { useRecommendationHome } from '../model/useRecommendationHome'
import CollectionHistoryShelf from './CollectionHistoryShelf.vue'
import DailyMixCard from './DailyMixCard.vue'
import RadioStationCard from './RadioStationCard.vue'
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
defineEmits<{
  play: [tracks: PlaybackTrack[], index: number, shuffled?: boolean, context?: CollectionListeningContext]
  radio: [kind: RecommendationSeed, id: string, title?: string, navigate?: boolean]
  playlist: [playlist: Playlist]
  history: [view: ListeningCollectionView]
  collection: [collection: RecommendationCollection]
  open: [destination: CatalogDestination | DiscoveryDestination]
  like: [track: CatalogTrack]
  download: [track: CatalogTrack]
}>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const native = isNativeApp()
const { daily, weekly, mix, releases, stations, thematic, stationsCached, loading } = useRecommendationHome(
  () => props.visible && native ? props.profile : undefined,
  () => props.sourcePlayback && !props.offline,
)
const homeStations = computed(() => interleaveRadioStations(stations.value))
const radioAvailable = computed(() => props.sourcePlayback && !props.offline && !stationsCached.value)
const recordings = computed(() => recommendationTracks(mix.value).flatMap(track => track.kind === 'catalog' ? [track.recording] : []))
const weeklyReleases = computed(() => releases.value.flatMap(item => item.release ? [item.release] : []).slice(0, 10))
</script>

<template>
  <section v-if="visible && native && (loading || daily)" :class="$style.mix" :aria-busy="loading">
    <UiSkeleton v-if="loading && !daily" />
    <DailyMixCard v-else-if="daily" :collection="daily" :tracks="recordings" @open="$emit('collection', daily)" />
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
        <UiButton v-if="weekly" variant="ghost" @click="$emit('collection', weekly)">{{ t('recommendationShowAll') }}</UiButton>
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
      <ThematicCard v-for="theme in thematic" :key="theme.collection.id" :theme="theme" @open="$emit('collection', theme.collection)" />
    </UiMediaSlider>
  </template>
  <slot />
</template>

<style module lang="scss">
.mix {
  padding: var(--space-md);
  margin-block-end: var(--space-sm);
}
</style>
