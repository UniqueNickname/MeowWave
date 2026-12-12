<script setup lang="ts">
import type { PlaybackTrack } from '../../../entities/playback-queue'
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { CatalogDestination, CatalogTrack, DiscoveryDestination } from '../../../shared/platform'
import type { RecommendationItem, RecommendationSeed } from '../../../shared/platform/recommendations'
import { Radio } from '@lucide/vue'
import { computed, onScopeDispose, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { CatalogMediaCard } from '../../../entities/catalog-entry'
import { isNativeApp, readCatalogPage } from '../../../shared/platform'
import { readRecommendationItems } from '../../../shared/platform/recommendations'
import { notify, UiAlbumCard, UiButton, UiCollectionActions, UiMediaGrid, UiMediaSlider, UiSkeleton } from '../../../shared/ui'
import { recommendationTracks } from '../model/tracks'
import { useRecommendationHome } from '../model/useRecommendationHome'
import RecommendationMix from './RecommendationMix.vue'

const props = defineProps<{
  visible: boolean
  profile: string
  sourcePlayback: boolean
  offline?: boolean
  busy: boolean
  downloaded: ReadonlySet<string>
  activeRecording?: string
  playing?: boolean
  likeState: (track: CatalogTrack) => CatalogTrack['like']
}>()
const emit = defineEmits<{
  play: [tracks: PlaybackTrack[], index: number, shuffled?: boolean]
  radio: [kind: RecommendationSeed, id: string, title?: string]
  open: [destination: CatalogDestination | DiscoveryDestination]
  like: [track: CatalogTrack]
  download: [track: CatalogTrack]
}>()
const { t, locale } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const native = isNativeApp()
const { daily, weekly, mix, releases, stations, stationsCached, mixCached, loading } = useRecommendationHome(
  () => props.visible && native ? props.profile : undefined,
  (items, cached) => props.sourcePlayback && !props.offline
    && (cached || items.every(item => !item.recording || props.downloaded.has(item.recording.id))),
)
const detail = ref<'mix' | 'weekly'>()
const releaseFeed = ref<RecommendationItem[]>([])
const cursor = ref<string>()
const loadingReleases = ref(false)
const fetchingTracks = ref(false)
let request = 0
const radioKinds = [
  { kind: 'artist', title: 'recommendationArtistRadio' },
  { kind: 'recording', title: 'recommendationTrackRadio' },
] as const
const mixOffline = computed(() => Boolean(props.offline || mixCached.value))
const radioAvailable = computed(() => props.sourcePlayback && !props.offline && !stationsCached.value)
const mixTracks = computed(() => recommendationTracks(mix.value))
const playableMix = computed(() => mixTracks.value.filter(track => track.kind === 'catalog'
  && (!mixOffline.value || props.downloaded.has(track.recording.id))))
const recordings = computed(() => mixTracks.value.flatMap(track => track.kind === 'catalog' ? [track.recording] : []))
const weeklyReleases = computed(() => releases.value.flatMap(item => item.release ? [item.release] : []))
const fullReleases = computed(() => releaseFeed.value.flatMap(item => item.release ? [item.release] : []))

function reset() {
  request++
  detail.value = undefined
  releaseFeed.value = []
  cursor.value = undefined
  loadingReleases.value = false
  fetchingTracks.value = false
}
watch([() => props.visible, () => props.profile], reset)
onScopeDispose(reset)

function playMix(shuffled = false) {
  if (playableMix.value.length) emit('play', playableMix.value, 0, shuffled)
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
  if (token === request && tracks.length) emit('play', tracks, 0, false)
}

function stationsOf(kind: RecommendationSeed) {
  return stations.value.filter(station => station.seed_kind === kind && station.title).slice(0, 5)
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
      @play="(tracks, index) => $emit('play', tracks, index)" @open="$emit('open', $event)"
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
    <section v-if="visible && native" :class="$style.mix" :aria-busy="loading">
      <h2>{{ t('recommendationDailyMix') }}</h2>
      <UiSkeleton v-if="loading && !daily" />
      <template v-else-if="daily">
        <p>{{ t('recommendationTrackCount', { count: recordings.length }) }}</p>
        <div :class="$style.buttons">
          <UiButton v-if="sourcePlayback" :disabled="busy || !playableMix.length" @click="playMix()">{{ t('collectionPlay') }}</UiButton>
          <UiButton variant="ghost" @click="detail = 'mix'">{{ t('recommendationOpenMix') }}</UiButton>
        </div>
      </template>
      <p v-else>{{ t('recommendationEmptyMix') }}</p>
    </section>
    <slot />
    <template v-if="visible && native">
      <UiMediaSlider :title="t('recommendationWeekly')" :previous-label="t('carouselPrevious')" :next-label="t('carouselNext')">
        <template #header-actions>
          <UiButton v-if="weekly" variant="ghost" @click="showWeekly">{{ t('recommendationShowAll') }}</UiButton>
        </template>
        <UiSkeleton v-if="loading && !weeklyReleases.length" shape="square" />
        <CatalogMediaCard v-for="release in weeklyReleases" :key="release.id" :entry="{ kind: 'release', release }" release-date @open="$emit('open', $event)" />
        <p v-if="!loading && !weeklyReleases.length">{{ t('recommendationEmptyWeekly') }}</p>
      </UiMediaSlider>
      <UiMediaSlider v-for="{ kind, title } in radioKinds" :key="kind" :title="t(title)" :previous-label="t('carouselPrevious')" :next-label="t('carouselNext')">
        <UiSkeleton v-if="loading && !stationsOf(kind).length" shape="square" />
        <UiAlbumCard
          v-for="station in stationsOf(kind)" :key="station.id" :title="station.title ?? ''" :interactive="radioAvailable"
          :play-label="radioAvailable ? t('recommendationStartRadio') : undefined"
          @open="$emit('radio', kind, station.seed_id, station.title)" @play="$emit('radio', kind, station.seed_id, station.title)"
        >
          <template #fallback><Radio :size="30" aria-hidden="true" /></template>
        </UiAlbumCard>
        <p v-if="!loading && !stationsOf(kind).length">{{ t('recommendationEmptyRadio') }}</p>
      </UiMediaSlider>
    </template>
    <slot name="library" />
  </template>
</template>

<style module lang="scss">
.mix {
  padding: var(--space-lg);
  margin-block-end: var(--space-lg);
  border: 1px solid var(--color-panel-border);
  border-radius: var(--radius-panel);
  background: var(--color-elevated);
}

.buttons {
  display: flex;
  flex-wrap: wrap;
  gap: var(--space-sm);
}
</style>
