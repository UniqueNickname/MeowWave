<script setup lang="ts">
import type { PlaybackTrack } from '../../../entities/playback-queue'
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { CatalogTrack, CatalogView, CollectionListeningContext, Playlist } from '../../../shared/platform'
import type { ListeningCollectionView } from '../../../shared/platform/listening'
import type { RecommendationCollection, RecommendationSeed } from '../../../shared/platform/recommendations'
import type { ThematicCollection } from '../model/thematicCollections'
import { Play } from '@lucide/vue'
import { computed, onActivated, onDeactivated, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { CatalogMediaCard } from '../../../entities/catalog-entry'
import { collectionListeningContext, isNativeApp } from '../../../shared/platform'
import { UiButton, UiMediaGrid, UiMediaSlider, UiPanel, UiSkeleton } from '../../../shared/ui'
import waveCrystal from '../assets/wave-crystal.png'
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
const hasDaily = computed(() => Boolean(daily.value && recordings.value.length))
const hasRecordings = (theme: ThematicCollection) => theme.items.some(item => item.recording)
const homeAcoustic = computed(() => acoustic.value.filter(hasRecordings))
const homeSpecialized = computed(() => [...discovery.value, ...forgotten.value].filter(hasRecordings))
const homeThematic = computed(() => thematic.value.filter(hasRecordings))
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
  <div v-show="!thematicOnly" :class="$style.home">
    <div v-if="visible && native && ((sourcePlayback && !offline) || loading || hasDaily)" :class="$style.hero">
      <button v-if="sourcePlayback && !offline" type="button" :class="$style.wave" :aria-label="t('recommendationWave')" :disabled="busy" @click="$emit('wave')">
        <span :class="$style.crystal">
          <img :src="waveCrystal" alt="">
          <span :class="$style['wave-play']"><Play :size="20" fill="currentColor" aria-hidden="true" /></span>
        </span>
        <span :class="$style['wave-copy']">
          <strong>{{ t('recommendationWave') }}</strong>
          <span>{{ t('recommendationWaveDescription') }}</span>
        </span>
      </button>
      <section v-if="loading || hasDaily" :class="$style.mix" :aria-busy="loading">
        <UiSkeleton v-if="loading && !hasDaily" />
        <DailyMixCard v-else-if="hasDaily && daily" :collection="daily" :tracks="recordings" @open="$emit('daily', daily.id)" />
      </section>
    </div>
    <UiPanel v-if="visible && native" :class="$style.shelves">
      <CollectionHistoryShelf
        :class="$style.shelf" view="collections" :profile="profile" :username="username" :playlist-artwork="playlistArtwork"
        :offline="offline" :source-playback="sourcePlayback" :busy="busy" :downloaded="downloaded"
        @open="$emit('open', $event)" @playlist="$emit('playlist', $event)" @collection="$emit('collection', $event)" @show-all="$emit('history', $event)"
        @radio="(kind, id, title, navigate) => $emit('radio', kind, id, title, navigate)"
        @play="(tracks, index, shuffled, context) => $emit('play', tracks, index, shuffled, context)"
      />
      <slot name="library" />
      <UiMediaSlider v-if="loading || weeklyReleases.length" :class="$style.shelf" :title="t('recommendationWeekly')" :previous-label="t('carouselPrevious')" :next-label="t('carouselNext')">
        <template #header-actions>
          <UiButton v-if="weekly && weeklyHasMore" variant="ghost" @click="$emit('collection', weekly)">
            {{ t('recommendationShowAll') }}
          </UiButton>
        </template>
        <UiSkeleton v-if="loading && !weeklyReleases.length" shape="square" />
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
      <UiMediaSlider v-if="homeAcoustic.length" :class="$style.shelf" :title="t('recommendationAcoustic')" :previous-label="t('carouselPrevious')" :next-label="t('carouselNext')">
        <ThematicCard v-for="entry in homeAcoustic" :key="entry.collection.series_id ?? entry.collection.id" :theme="entry" :playable="canPlayTheme(entry)" @open="$emit('collection', entry.collection)" @play="playTheme(entry)" />
      </UiMediaSlider>
      <UiMediaSlider v-if="homeSpecialized.length" :class="$style.shelf" :title="t('recommendationSpecialized')" :previous-label="t('carouselPrevious')" :next-label="t('carouselNext')">
        <ThematicCard v-for="entry in homeSpecialized" :key="entry.collection.kind" :theme="entry" :playable="canPlayTheme(entry)" @open="$emit('collection', entry.collection)" @play="playTheme(entry)" />
      </UiMediaSlider>
      <UiMediaSlider v-if="homeThematic.length" :class="$style.shelf" :title="t('recommendationThematic')" :previous-label="t('carouselPrevious')" :next-label="t('carouselNext')">
        <ThematicCard v-for="theme in homeThematic" :key="theme.collection.id" :theme="theme" :playable="canPlayTheme(theme)" @open="$emit('collection', theme.collection)" @play="playTheme(theme)" />
      </UiMediaSlider>
    </UiPanel>
    <slot />
  </div>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.home {
  display: grid;
  gap: var(--workspace-gap);
  min-inline-size: 0;
}

.hero {
  display: grid;
  grid-template-columns: minmax(0, 2.25fr) minmax(0, 1fr);
  gap: var(--workspace-gap);
}

.hero > :only-child {
  grid-column: 1 / -1;
}

.wave {
  display: flex;
  align-items: center;
  gap: var(--space-md);
  min-inline-size: 0;
  min-block-size: 6rem;
  padding: var(--space-sm) var(--space-md);
  border: var(--border-width) solid var(--glass-border);
  border-radius: var(--radius-panel);
  background: var(--glass-fill);
  color: var(--color-text-primary);
  cursor: pointer;

  @include type.text-inherit;
  @include type.text-align-start;
}

.wave:disabled {
  opacity: 0.65;
  cursor: default;
}

.crystal {
  position: relative;
  display: grid;
  flex: none;
  place-items: center;
  inline-size: 5rem;
  block-size: 5rem;
}

.crystal img {
  position: absolute;
  inset: 0;
  inline-size: 100%;
  block-size: 100%;
  object-fit: contain;
}

.wave-play {
  position: relative;
  display: grid;
  place-items: center;
  inline-size: var(--control-size);
  block-size: var(--control-size);
  border-radius: 50%;
  background: var(--fill-accent);
  color: var(--color-on-accent);
  transition: transform var(--motion-duration-fast) var(--motion-ease);
}

.wave:hover:enabled .wave-play {
  transform: scale(1.08);
}

.wave-copy {
  display: grid;
  min-inline-size: 0;
  gap: var(--space-xs);
}

.wave-copy strong {
  @include type.text-style(lead);
  @include type.text-weight(extra-bold);
}

.wave-copy span {
  color: var(--color-text-secondary);

  @include type.text-style(secondary);
}

.mix {
  display: grid;
  min-inline-size: 0;
}

.shelves {
  min-inline-size: 0;
  padding: var(--space-lg);
}

.shelf {
  min-inline-size: 0;
}

@media (width <= 64rem) {
  .hero {
    grid-template-columns: minmax(0, 1fr);
    gap: var(--space-sm);
  }
}

@media (prefers-reduced-motion: reduce) {
  .wave-play {
    transition: none;
  }
}

@media (width > 64rem) {
  :global(:root[data-ambient-desktop]) .home {
    min-block-size: 100%;
    grid-template-rows: auto minmax(min-content, 1fr);
  }

  :global(:root[data-ambient-desktop]) .hero {
    grid-template-columns: minmax(0, 1fr) clamp(400px, 30.48%, 470px);
    grid-template-rows: 96px;
    align-items: start;
  }

  :global(:root[data-ambient-desktop]) .shelves {
    --ag-shelf-heading-size: 26px;
    --ag-shelf-heading-line: 34px;
    --ag-shelf-header-gap: 10px;
    --ag-shelf-viewport-padding: 0;
    --ag-card-title-offset: 4px;

    padding: 17px 23px 24px;
    background-color: transparent;
    background-image: var(--ag-shelf-fill);
  }
}
</style>
