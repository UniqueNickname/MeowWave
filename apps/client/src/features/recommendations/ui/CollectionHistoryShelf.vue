<script setup lang="ts">
import type { PlaybackTrack } from '../../../entities/playback-queue'
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { CatalogView, CollectionListeningContext, Playlist } from '../../../shared/platform'
import type { ListeningCollection, ListeningCollectionView } from '../../../shared/platform/listening'
import type { RecommendationCollection, RecommendationSeed } from '../../../shared/platform/recommendations'
import { Heart, ListMusic } from '@lucide/vue'
import { computed, onActivated, onDeactivated, onScopeDispose, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { CatalogMediaCard } from '../../../entities/catalog-entry'
import { collectionListeningContext, readPlaylistItems } from '../../../shared/platform'
import { notify, UiAlbumCard, UiButton, UiMediaGrid, UiMediaSlider, UiSkeleton } from '../../../shared/ui'
import { acousticPresentation } from '../model/acousticPresentation'
import { historyPlayback } from '../model/historyPlayback'
import { thematicArtwork } from '../model/thematicArtwork'
import { collectionArtworkKey, specializedTitleKey, thematicTitleKey } from '../model/thematicCollections'
import { useCollectionHistory } from '../model/useCollectionHistory'
import DailyMixCollage from './DailyMixCollage.vue'
import RadioStationCard from './RadioStationCard.vue'

const props = defineProps<{
  profile: string
  view: ListeningCollectionView
  full?: boolean
  offline?: boolean
  sourcePlayback: boolean
  busy: boolean
  downloaded: ReadonlySet<string>
  username?: string
  playlistArtwork?: (id: string) => string | null
}>()
const emit = defineEmits<{
  open: [destination: CatalogView]
  playlist: [playlist: Playlist]
  collection: [collection: RecommendationCollection]
  radio: [kind: RecommendationSeed, id: string, title?: string, navigate?: boolean]
  play: [tracks: PlaybackTrack[], index: number, shuffled?: boolean, context?: CollectionListeningContext]
  showAll: [view: ListeningCollectionView]
}>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const foreground = ref(true)
let wasDeactivated = false
onDeactivated(() => { foreground.value = false; wasDeactivated = true })
const { items, cursor, cached, loading, failed, load } = useCollectionHistory(
  () => props.profile,
  () => props.view,
  () => foreground.value && !props.full && !props.offline,
)
onActivated(() => {
  foreground.value = true
  if (wasDeactivated && !props.offline) void load(true)
  wasDeactivated = false
})
const title = computed(() => t(props.view === 'collections' ? 'historyRecentCollections' : 'historyFrequentCollections'))
const visibleItems = computed(() => items.value.filter(item =>
  item.release || item.artist || item.kind === 'liked' || item.station || item.collection || item.playlist_title))
const cards = computed(() => props.full ? visibleItems.value : visibleItems.value.slice(0, 10))
const hasMoreCards = computed(() => visibleItems.value.length > cards.value.length || Boolean(cursor.value && !cached.value))
const pending = ref(false)
let generation = 0
watch([() => props.profile, () => props.view], () => { generation++; pending.value = false })
onScopeDispose(() => { generation++ })
const canPlay = computed(() => props.sourcePlayback && !props.busy && !pending.value)
const radioEnabled = computed(() => props.sourcePlayback && !props.offline && !cached.value && !props.busy && !pending.value)

async function open(item: ListeningCollection) {
  if (pending.value) return
  if (item.collection) {
    emit('collection', item.collection)
  } else if (item.release) {
    const release = item.release
    emit('open', { kind: 'release', id: release.id, title: release.title, groupId: release.type === 'album' ? release.group_id : undefined, artist: release.artists.map(artist => artist.name).join(', '), year: release.release_date?.slice(0, 4) })
  } else if (item.kind === 'artist' && item.artist) {
    emit('open', { kind: 'artist', id: item.artist.id, title: item.artist.name })
  } else if (item.kind === 'liked') {
    emit('open', { kind: 'liked' })
  } else if (item.station && radioEnabled.value) {
    emit('radio', item.station.seed_kind, item.station.seed_id, item.station.title, true)
  } else if (item.kind === 'playlist') {
    const token = generation
    pending.value = true
    try {
      const page = await readPlaylistItems(item.id, null, null)
      if (token === generation) emit('playlist', page.playlist)
    } catch {
      if (token === generation) notify.error(t('playlistLoadError'))
    } finally {
      if (token === generation) pending.value = false
    }
  }
}

function collectionTitle(collection: NonNullable<ListeningCollection['collection']>) {
  if (collection.kind === 'daily_mix') return t('recommendationDailyMix')
  if (collection.kind === 'weekly_releases') return t('recommendationWeekly')
  const specialized = specializedTitleKey(collection.kind)
  if (specialized) return t(specialized)
  if (collection.kind === 'thematic') return t(thematicTitleKey(collection))
  return acousticPresentation(t, collection).title
}

async function play(item: ListeningCollection) {
  if (!canPlay.value) return
  if (item.station) {
    if (radioEnabled.value) emit('radio', item.station.seed_kind, item.station.seed_id, item.station.title, false)
    return
  }
  if (item.kind !== 'album' && item.kind !== 'artist' && item.kind !== 'liked' && item.kind !== 'playlist' && item.kind !== 'mix' && item.kind !== 'weekly' && item.kind !== 'thematic' && item.kind !== 'acoustic' && item.kind !== 'discovery' && item.kind !== 'forgotten') return
  const token = generation
  pending.value = true
  try {
    const tracks = await historyPlayback(item, props.downloaded, Boolean(props.offline), () => token === generation)
    if (token !== generation) return
    if (tracks.length) emit('play', tracks, 0, false, collectionListeningContext(item.kind, item.id))
    else notify.error(t('historyNoPlayable'))
  } catch {
    if (token === generation) notify.error(t('recommendationLoadError'))
  } finally {
    if (token === generation) pending.value = false
  }
}
</script>

<template>
  <div v-if="full || cards.length || loading" :class="{ [$style.page]: full }" :aria-busy="loading || pending">
    <p v-if="full && cached">
      {{ t('catalogCached') }}
    </p>
    <component
      :is="full ? UiMediaGrid : UiMediaSlider"
      :title="title"
      v-bind="full ? { count: cards.length } : { previousLabel: t('carouselPrevious'), nextLabel: t('carouselNext') }"
    >
      <template v-if="!full && cards.length && hasMoreCards" #header-actions>
        <UiButton variant="ghost" @click="$emit('showAll', view)">
          {{ t('recommendationShowAll') }}
        </UiButton>
      </template>
      <template v-for="item in cards" :key="`${item.kind}:${item.identity_key ?? item.id}`">
        <CatalogMediaCard
          v-if="item.release" :entry="{ kind: 'release', release: item.release }"
          :play-label="canPlay ? t('collectionPlay') : undefined"
          @open="open(item)" @play="play(item)"
        />
        <CatalogMediaCard
          v-else-if="item.artist" :entry="{ kind: 'artist', artist: item.artist }"
          :play-label="canPlay ? t('collectionPlay') : undefined"
          @open="open(item)" @play="play(item)"
        />
        <UiAlbumCard
          v-else-if="item.kind === 'liked'" :title="t('libraryLikedTracks')" fallback-gradient
          :play-label="canPlay ? t('collectionPlay') : undefined" @open="open(item)" @play="play(item)"
        >
          <template #fallback>
            <Heart :size="36" aria-hidden="true" />
          </template>
        </UiAlbumCard>
        <RadioStationCard
          v-else-if="item.station" :station="item.station" :enabled="radioEnabled" separate-open
          @open="open(item)" @play="play(item)"
        />
        <UiAlbumCard
          v-else-if="item.collection" :title="collectionTitle(item.collection)"
          :multiline-subtitle="item.collection.kind === 'acoustic'"
          :subtitle="item.collection.kind === 'acoustic' ? acousticPresentation(t, item.collection).artistPreview : 'MeowWave'" :artwork="(item.collection.kind === 'thematic' || item.collection.kind === 'acoustic' || specializedTitleKey(item.collection.kind)) ? thematicArtwork(collectionArtworkKey(item.collection)) : undefined"
          :play-label="canPlay ? t('collectionPlay') : undefined"
          @open="open(item)" @play="play(item)"
        >
          <template v-if="item.collection.kind === 'daily_mix'" #fallback>
            <DailyMixCollage :id="item.collection.id" :collection="item.collection" fetch-missing />
          </template>
        </UiAlbumCard>
        <UiAlbumCard
          v-else-if="item.playlist_title" :title="item.playlist_title"
          :subtitle="t('collectionPlaylist')"
          :artwork="playlistArtwork?.(item.id)" :play-label="canPlay ? t('collectionPlay') : undefined"
          @open="open(item)" @play="play(item)"
        >
          <template #fallback>
            <ListMusic :size="30" aria-hidden="true" />
          </template>
        </UiAlbumCard>
      </template>
      <UiSkeleton v-if="loading && !cards.length" shape="square" />
    </component>
    <p v-if="full && !loading && !failed && !cards.length">
      {{ t('historyEmptyCollections') }}
    </p>
    <UiButton v-if="full && failed" variant="ghost" :disabled="loading" @click="load(true)">
      {{ t('authRetry') }}
    </UiButton>
    <UiButton v-else-if="full && cursor" variant="ghost" :disabled="loading" @click="load()">
      {{ t('recommendationMore') }}
    </UiButton>
  </div>
</template>

<style module lang="scss">
.page {
  min-inline-size: 0;
  padding: var(--space-md);
}
</style>
