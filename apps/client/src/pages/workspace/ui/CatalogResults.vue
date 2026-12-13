<script setup lang="ts">
import type { PlaybackTrack } from '../../../entities/playback-queue'
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { CatalogDestination, CatalogEntry, CatalogFilter, CatalogTrack, CatalogView, DiscoveryDestination, DiscoveryRequest, DownloadItem } from '../../../shared/platform'
import type { QueuedDownload } from '../../../shared/platform/downloads'
import { Heart, Music2 } from '@lucide/vue'
import { computed, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { CatalogMediaCard, catalogReleaseMembers, CatalogRow, discoveryReleaseMembers, useReleaseDownloadInventory } from '../../../entities/catalog-entry'
import { TrackMenuButton, trackMenuTarget } from '../../../entities/playback-queue'
import { DiscoveryResults, ExternalSearchPanel, useAlbumDownloadQueue, useCatalogDiscovery } from '../../../features/discover-music'
import { CollectionDownloadButton, TrackDownloadButton } from '../../../features/manage-downloads'
import { readCatalogPage } from '../../../shared/platform'
import { notify, UiButton, UiCollectionActions, UiIconButton, UiMediaGrid, UiMediaSlider, UiSkeleton, UiTrackList } from '../../../shared/ui'
import { localCollectionDownloads } from '../model/localCollectionDownloads'
import FollowArtistButton from './FollowArtistButton.vue'
import MetadataResults from './MetadataResults.vue'
import SavedAlbumButton from './SavedAlbumButton.vue'

const props = defineProps<{
  view: CatalogView
  items: CatalogEntry[]
  cursor: string | null
  cached: boolean
  loading: boolean
  error?: keyof Messages
  likeSaving: boolean
  likesPending: boolean
  likeError?: keyof Messages
  canAddToPlaylist: boolean
  playlists?: { id: string; title: string }[]
  sourcePlayback: boolean
  audioBusy: boolean
  audioResolving?: boolean
  activeRecordingId?: string
  activeTrackKey?: string
  playing?: boolean
  downloadBusy?: boolean
  downloadedIds?: ReadonlySet<string>
  downloadItems?: DownloadItem[]
  queuedDownloads?: QueuedDownload[]
  pendingIds?: ReadonlySet<string>
  searchRevision: number
  libraryRevision?: number
}>()
const emit = defineEmits<{ filter: [value?: CatalogFilter]; more: []; enqueue: [recording: CatalogTrack]; addToPlaylist: [recording: CatalogTrack]; toggleLike: [recording: CatalogTrack]; playContext: [tracks: PlaybackTrack[], index: number, shuffled?: boolean]; collectionSubtitle: [subtitle: string]; download: [recording: CatalogTrack]; removeDownload: [item: DownloadItem]; published: []; openCatalog: [destination: CatalogDestination | DiscoveryDestination]; albumChanged: []; artistChanged: []; radio: [artistId: string]; discoveryRadio: [providerId: string] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const albumDownloads = useAlbumDownloadQueue()
const releaseInventory = useReleaseDownloadInventory()
const matched = ref<CatalogTrack[]>([])
const externalQuery = computed(() => props.sourcePlayback && props.view.kind === 'search' ? props.view.query : undefined)
const discoveryRequest = computed<DiscoveryRequest | undefined>(() => props.view.kind === 'search'
  ? { q: props.view.query }
  : props.view.kind === 'discovery' ? { scope: props.view.scope, id: props.view.id } : undefined)
const { result: discovery, loading: discoveryLoading, failed: discoveryFailed, load: loadDiscovery } = useCatalogDiscovery(() => discoveryRequest.value, () => props.searchRevision)
const discoveryAlbum = computed(() => {
  const view = props.view
  if (view.kind !== 'discovery' || view.scope !== 'release') return false
  return discovery.value?.albums.some(album => album.id === view.id && album.release_type === 'album') ?? false
})
const rawSearch = ref(false)
const fallback = computed(() => !discoveryLoading.value && (discoveryFailed.value || !discovery.value?.tracks.length))
const shouldSearchExternal = computed(() => Boolean(externalQuery.value && (fallback.value || rawSearch.value)))
const showExternal = computed(() => Boolean(shouldSearchExternal.value && props.view.kind === 'search'
  && (!props.view.filter || props.view.filter === 'recording')))
watch([externalQuery, () => props.searchRevision], () => { rawSearch.value = false }, { flush: 'sync' })
watch([externalQuery, () => props.searchRevision], () => { matched.value = [] }, { flush: 'sync' })

const localDownloads = computed(() => {
  const view = props.view
  if (view.kind === 'discovery' && !discovery.value?.tracks.length) {
    const membership = view.scope === 'release' ? releaseInventory?.membership({ discoveryId: view.id, catalogId: view.catalogId }) : undefined
    return localCollectionDownloads(view, props.downloadItems ?? [], membership)
  }
  if (view.kind === 'release' && !props.items.length) {
    return localCollectionDownloads(view, props.downloadItems ?? [], releaseInventory?.membership({ catalogId: view.id }))
  }
  return []
})
const localCollection = computed(() => localDownloads.value.length > 0)

const mergedItems = computed(() => {
  if (localCollection.value) return localDownloads.value
  if (props.view.kind === 'release') return props.items
  const seen = new Set<string>()
  const entries: CatalogEntry[] = []
  for (const item of props.items) {
    const key = item.kind === 'recording' ? `track-${item.recording.id}` : item.kind === 'artist' ? `artist-${item.artist.id}` : `release-${item.release.id}`
    if (seen.has(key)) continue
    seen.add(key)
    entries.push(item)
  }
  if (showExternal.value) {
    for (const recording of matched.value) {
      const key = `track-${recording.id}`
      if (seen.has(key)) continue
      seen.add(key)
      entries.push({ kind: 'recording', recording })
    }
  }
  return entries
})
const artistEntries = computed(() => mergedItems.value.filter(item => item.kind === 'artist'))
const releaseEntries = computed(() => mergedItems.value.filter(item => item.kind === 'release'))
const trackEntries = computed(() => mergedItems.value.filter(item => item.kind === 'recording'))
const expanded = ref(false)
watch(() => props.view, () => { expanded.value = false })
const artistTracks = computed(() => trackEntries.value.slice(0, 10))
const visibleTracks = computed(() => props.view.kind === 'artist'
  ? artistTracks.value.slice(0, expanded.value ? 10 : 5)
  : trackEntries.value)
const artistReleaseGroups = computed(() => {
  const sorted = [...releaseEntries.value].sort((a, b) => (b.release.release_date ?? '').localeCompare(a.release.release_date ?? ''))
  return [
    { label: 'artistSingles' as const, items: sorted.filter(item => ['single', 'ep'].includes(item.release.type ?? '')) },
    { label: 'artistAlbums' as const, items: sorted.filter(item => item.release.type === 'album') },
    { label: 'artistOtherReleases' as const, items: sorted.filter(item => !['album', 'single', 'ep'].includes(item.release.type ?? '')) },
  ]
})
const collectionBusy = ref(false)
const albumTracks = computed(() => trackEntries.value.map(item => item.recording))
const albumDownloadCount = computed(() => albumTracks.value.filter(track => props.downloadedIds?.has(track.id)).length)
const albumTrackTotal = computed(() => localCollection.value || props.cursor || props.loading || props.error ? undefined : albumTracks.value.length)
const albumDownloaded = computed(() => albumDownloadCount.value > 0 && albumDownloadCount.value === albumTrackTotal.value)

// The explicit album page has already loaded the tracklist. Reuse it for
// badges; never issue a second request from an album card.
watch([() => props.view, discovery, discoveryLoading, () => props.items, () => props.loading, () => props.cursor, () => props.error, () => props.cached], () => {
  const view = props.view
  if (view.kind === 'discovery' && view.scope === 'release') {
    const page = discovery.value
    if (!discoveryLoading.value && page && !page.partial && page.next_offset === null) {
      releaseInventory?.remember({ discoveryId: view.id }, discoveryReleaseMembers(page.tracks))
    }
  } else if (view.kind === 'release' && !props.loading && !props.cursor && !props.error && !props.cached) {
    releaseInventory?.remember({ catalogId: view.id }, catalogReleaseMembers(props.items.flatMap(item => item.kind === 'recording' ? [item.recording] : [])))
  }
}, { immediate: true, flush: 'post' })

watch([() => props.view, trackEntries, releaseEntries, () => props.cursor], () => {
  if (props.view.kind === 'release') {
    const list = albumTracks.value
    const parts = [props.view.artist, props.view.year]
    if (!props.cursor && list.length) {
      parts.push(t('playlistItemCount', { count: list.length }))
      if (list.every(track => track.duration_ms != null)) {
        const ms = list.reduce((sum, track) => sum + (track.duration_ms ?? 0), 0)
        parts.push(t('collectionDuration', { hours: Math.floor(ms / 3600000), minutes: Math.floor(ms / 60000) % 60 }))
      }
    }
    emit('collectionSubtitle', parts.filter(Boolean).join(' · '))
  } else if (props.view.kind === 'artist') {
    emit('collectionSubtitle', !props.cursor ? t('collectionReleases', { count: releaseEntries.value.length }) : '')
  }
}, { immediate: true })

async function albumAction(action: 'download' | 'play' | 'shuffle') {
  if (props.view.kind !== 'release' || collectionBusy.value) return
  const view = props.view
  const list = [...albumTracks.value]
  collectionBusy.value = true
  try {
    if (action === 'download') {
      const entries = (tracks: CatalogTrack[]) => tracks.map(track => ({ kind: 'catalog' as const, track, album: view.title }))
      await albumDownloads?.enqueuePages(entries(list), props.cursor, async (cursor) => {
        const page = await readCatalogPage(view, cursor)
        return { entries: entries(page.items.flatMap(item => item.kind === 'recording' ? [item.recording] : [])), next: page.next_cursor }
      }, () => notify.error(t('catalogUnavailable')), { id: `album:${view.id}`, title: view.title })
      return
    }
    let next = props.cursor
    const seen = new Set<string>()
    while (next) {
      if (seen.has(next)) throw new Error('Repeated album cursor')
      seen.add(next)
      const page = await readCatalogPage(view, next)
      if (props.view !== view) return
      list.push(...page.items.flatMap(item => item.kind === 'recording' ? [item.recording] : []))
      next = page.next_cursor
    }
    if (props.view !== view || !list.length) return
    emit('playContext', list.map(recording => ({ kind: 'catalog', recording })), 0, action === 'shuffle')
  } catch {
    notify.error(t('catalogUnavailable'))
  } finally {
    collectionBusy.value = false
  }
}

const matchedIds = computed(() => new Set(matched.value.map(track => track.id)))
function play(index: number) {
  emit('playContext', (props.view.kind === 'artist' ? artistTracks.value : trackEntries.value).map(item => ({ kind: 'catalog', recording: item.recording, ...(localCollection.value ? { searchUnregistered: false } : {}) })), index)
}

const filters = [
  { value: undefined, label: 'catalogAll' },
  { value: 'recording', label: 'catalogRecordings' },
  { value: 'artist', label: 'catalogArtists' },
  { value: 'release', label: 'catalogReleases' },
] as const
</script>

<template>
  <section :class="$style.catalog" :aria-label="'title' in view ? view.title : t(view.kind === 'search' ? 'catalogResults' : view.kind === 'liked' ? 'libraryLikedTracks' : view.kind === 'saved_albums' ? 'libraryAlbums' : 'catalogRecent')" :aria-busy="loading">
    <div v-if="view.kind === 'search'" :class="$style.filters" role="group" :aria-label="t('catalogFilter')">
      <UiButton
        v-for="filter in filters"
        :key="filter.label"
        :class="$style.filter"
        variant="ghost"
        :aria-pressed="view.filter === filter.value"
        :data-catalog-filter="filter.value ?? 'all'"
        @click="$emit('filter', filter.value)"
      >
        {{ t(filter.label) }}
      </UiButton>
    </div>
    <h2 v-else-if="view.kind === 'recent'">
      {{ t('catalogRecent') }}
    </h2>
    <UiCollectionActions
      v-if="view.kind === 'artist'" :playable="sourcePlayback && artistTracks.length > 0" :busy="audioBusy || loading"
      @play="shuffled => $emit('playContext', artistTracks.map(item => ({ kind: 'catalog', recording: item.recording })), 0, shuffled)"
    >
      <FollowArtistButton :key="view.id" :artist-id="view.id" :title="view.title" :library-revision="libraryRevision" @changed="$emit('artistChanged')" />
      <UiButton v-if="sourcePlayback && !cached" variant="ghost" @click="$emit('radio', view.id)">{{ t('recommendationStartRadio') }}</UiButton>
    </UiCollectionActions>
    <UiCollectionActions
      v-if="localCollection" :playable="sourcePlayback" :busy="audioBusy"
      @play="shuffled => $emit('playContext', trackEntries.map(item => ({ kind: 'catalog', recording: item.recording, searchUnregistered: false })), 0, shuffled)"
    >
      <SavedAlbumButton
        v-if="view.kind === 'release' && view.groupId" :key="view.groupId" :group-id="view.groupId" :library-revision="libraryRevision"
        @changed="$emit('albumChanged')"
      />
    </UiCollectionActions>
    <UiCollectionActions v-if="view.kind === 'release' && !localCollection" :playable="sourcePlayback && albumTracks.length > 0" :busy="audioBusy || loading || collectionBusy" @play="shuffled => albumAction(shuffled ? 'shuffle' : 'play')">
      <SavedAlbumButton
        v-if="view.groupId" :key="view.groupId" :group-id="view.groupId" :library-revision="libraryRevision"
        @changed="$emit('albumChanged')"
      />
      <CollectionDownloadButton
        v-if="sourcePlayback && albumTracks.length" :title="view.title" :complete="albumDownloaded" :count="albumDownloadCount" :total="albumTrackTotal"
        :active="albumDownloads?.active(`album:${view.id}`)"
        :downloading="collectionBusy"
        :disabled="audioBusy || loading" @download="albumAction('download')" @cancel="albumDownloads?.cancelCollection(`album:${view.id}`)"
      />
    </UiCollectionActions>
    <p v-if="cached || localCollection" role="status" :class="$style.feedback">
      {{ t('catalogCached') }}
    </p>
    <p v-if="likesPending" role="status" :class="$style.feedback">
      {{ t('likesPending') }}
    </p>
    <UiMediaSlider
      v-if="artistEntries.length" :title="t('catalogArtists')" size="artist"
      :previous-label="t('carouselPrevious')" :next-label="t('carouselNext')"
    >
      <CatalogMediaCard v-for="item in artistEntries" :key="item.artist.id" :entry="item" @open="$emit('openCatalog', $event)" />
    </UiMediaSlider>
    <UiMediaSlider
      v-if="view.kind !== 'artist' && releaseEntries.length" :title="t('catalogReleases')"
      :previous-label="t('carouselPrevious')" :next-label="t('carouselNext')"
    >
      <CatalogMediaCard v-for="item in releaseEntries" :key="item.release.id" :entry="item" @open="$emit('openCatalog', $event)" />
    </UiMediaSlider>
    <MetadataResults
      v-if="view.kind === 'search' && !discoveryLoading && (discoveryFailed || !discovery?.artists.length && !discovery?.albums.length && !discovery?.tracks.length)"
      :query="view.query" :revision="searchRevision" :filter="view.filter" :audio-search="showExternal"
      @open-catalog="$emit('openCatalog', $event)"
    />
    <h2 v-if="(view.kind === 'search' && (trackEntries.length || showExternal)) || (['artist', 'release'].includes(view.kind) && trackEntries.length)">
      {{ t(view.kind === 'artist' ? 'artistPopularTracks' : 'catalogRecordings') }}
    </h2>
    <UiTrackList v-if="visibleTracks.length" :hide-header="view.kind === 'artist'">
      <li v-for="(item, index) in visibleTracks" :key="view.kind === 'release' ? index : item.recording.id">
        <CatalogRow
          :entry="item" :position="index + 1" :album="view.kind === 'release' ? view.title : undefined" :download="downloadItems?.find(download => download.recording_id === item.recording.id)" :playing="playing" navigable :active="activeRecordingId === item.recording.id" :play-label="sourcePlayback ? t('trackPlay', { title: item.recording.title }) : undefined" :disabled="audioBusy"
          :resolving="audioResolving && activeRecordingId === item.recording.id"
          @play="play(index)" @open-artist="$emit('openCatalog', $event)">
          <template #actions>
            <UiIconButton
              compact v-if="item.recording.like" :disabled="likeSaving || item.recording.like.conflict"
              :label="t('trackLike', { title: item.recording.title })" :pressed="item.recording.like.active"
              :class="$style.like" @click="$emit('toggleLike', item.recording)"
            >
              <Heart :size="19" aria-hidden="true" />
            </UiIconButton>
            <TrackDownloadButton
              v-if="sourcePlayback" compact :title="item.recording.title" :downloaded="downloadedIds?.has(item.recording.id)"
              :downloading="pendingIds?.has(item.recording.id)" :disabled="audioBusy || downloadBusy"
              @download="$emit('download', item.recording)"
            />
            <TrackMenuButton :target="trackMenuTarget({ kind: 'catalog', recording: item.recording }, view.kind === 'release' ? view : undefined)" />
          </template>
          <template v-if="matchedIds.has(item.recording.id) || item.recording.like?.conflict || (item.recording.like?.pending && !likesPending)" #feedback>
            <small v-if="matchedIds.has(item.recording.id)">{{ t('musicMatchedSource') }}</small>
            <small v-if="item.recording.like?.conflict || (item.recording.like?.pending && !likesPending)">
              {{ t(item.recording.like.conflict ? 'likeNeedsReview' : 'likePending') }}
            </small>
          </template>
        </CatalogRow>
      </li>
    </UiTrackList>
    <UiButton
      v-if="view.kind === 'artist' && artistTracks.length > 5" variant="ghost"
      :aria-expanded="expanded" @click="expanded = !expanded"
    >
      {{ t(expanded ? 'artistShowLess' : 'artistShowAll') }}
    </UiButton>
    <template v-if="view.kind === 'artist'">
      <template v-for="group in artistReleaseGroups" :key="group.label">
        <UiMediaGrid v-if="group.items.length" :title="t(group.label)" :count="group.items.length">
          <CatalogMediaCard v-for="item in group.items" :key="item.release.id" :entry="item" discography @open="$emit('openCatalog', $event)" />
        </UiMediaGrid>
      </template>
    </template>
    <DiscoveryResults
      v-if="discovery && !localCollection" :result="discovery" :filter="view.kind === 'search' ? view.filter : undefined"
      :destination="view.kind === 'discovery' ? view : undefined" :revision="searchRevision" :local-tracks="trackEntries.map(item => item.recording)" :download-items="downloadItems" :queued-downloads="queuedDownloads" :download-busy="downloadBusy"
      :audio-busy="audioBusy" :source-playback="sourcePlayback" :loading="discoveryLoading" :hide-tracks="rawSearch" :active-track-key="activeTrackKey" :playing="playing"
      :audio-resolving="audioResolving"
      @open="$emit('openCatalog', $event)" @more="loadDiscovery(true)" @saved="$emit('published')" @remove-download="$emit('removeDownload', $event)"
      @play-context="(tracks, index, shuffled) => $emit('playContext', tracks, index, shuffled)" @collection-subtitle="$emit('collectionSubtitle', $event)"
    >
      <template #artist-actions>
        <UiButton
          v-if="sourcePlayback && view.kind === 'discovery' && view.scope === 'artist'"
          variant="ghost" :disabled="audioBusy"
          @click="$emit('discoveryRadio', view.id)"
        >
          {{ t('recommendationStartRadio') }}
        </UiButton>
        <FollowArtistButton
          v-if="view.kind === 'discovery' && view.scope === 'artist'" :key="view.id" :artist-id="view.id"
          :title="view.title" discovery :library-revision="libraryRevision" @changed="$emit('artistChanged')"
        />
      </template>
      <template #album-actions>
        <SavedAlbumButton
          v-if="view.kind === 'discovery' && view.scope === 'release' && discoveryAlbum"
          :key="view.id" :group-id="view.id" discovery :library-revision="libraryRevision" @changed="$emit('albumChanged')"
        />
      </template>
    </DiscoveryResults>
    <p v-if="discoveryLoading" role="status" :class="$style.feedback">
      {{ t('catalogLoading') }}
    </p>
    <p v-if="discoveryFailed && view.kind === 'discovery'" role="alert" :class="$style.error">
      {{ t('metadataUnavailable') }}
    </p>
    <UiButton v-if="discoveryFailed && view.kind === 'discovery'" variant="ghost" @click="loadDiscovery()">
      {{ t('authRetry') }}
    </UiButton>
    <UiButton v-if="externalQuery && !fallback && !rawSearch && view.kind === 'search' && (!view.filter || view.filter === 'recording')" id="search-audio-files" variant="ghost" @click="rawSearch = true">
      {{ t('discoverySearchFiles') }}
    </UiButton>
    <UiButton v-if="rawSearch && !fallback" variant="ghost" @click="rawSearch = false">
      {{ t('catalogResults') }}
    </UiButton>
    <div v-if="loading && !mergedItems.length" :class="$style.skeletons" aria-hidden="true">
      <UiSkeleton v-for="index in 5" :key="index" />
    </div>
    <p v-if="!mergedItems.length && !showExternal && !loading && !error && !discoveryLoading && !discoveryFailed && !discovery?.artists.length && !discovery?.albums.length && !discovery?.tracks.length" :class="$style.empty" role="status">
      <Music2 :size="28" aria-hidden="true" />
      {{ t(view.kind === 'search' ? 'catalogNoMatches' : view.kind === 'liked' ? 'likedTracksEmpty' : view.kind === 'saved_albums' ? 'libraryNoAlbums' : 'catalogEmpty') }}
    </p>
    <p v-if="loading" role="status" :class="$style.feedback">
      {{ t('catalogLoading') }}
    </p>
    <p v-if="error" role="alert" :class="[$style.feedback, $style.error]">
      {{ t(error) }}
    </p>
    <p v-if="likeError" role="alert" :class="[$style.feedback, $style.error]">
      {{ t(likeError) }}
    </p>
    <UiButton
      v-if="(cursor && !['release', 'liked'].includes(view.kind)) || (error && error !== 'catalogInvalidQuery')"
      id="catalog-more"
      variant="ghost"
      :disabled="loading"
      @click="$emit('more')"
    >
      {{ t(error ? 'authRetry' : 'catalogMore') }}
    </UiButton>
    <ExternalSearchPanel
      v-if="externalQuery && shouldSearchExternal"
      v-show="showExternal"
      :query="externalQuery" :revision="searchRevision" :audio-busy="audioBusy" :download-items="downloadItems" :queued-downloads="queuedDownloads" :download-busy="downloadBusy" :active-track-key="activeTrackKey" :playing="playing"
      :playlists="playlists"
      :catalog-empty="!mergedItems.length" :catalog-loading="loading" :catalog-failed="Boolean(error)"
      @matches="matched = $event" @remove-download="$emit('removeDownload', $event)"
      @play-context="(tracks, index) => $emit('playContext', tracks, index)"
      @saved="$emit('published')"
    />
  </section>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.catalog {
  padding: var(--space-md);
  min-inline-size: 0;
}

.filters {
  display: flex;
  flex-wrap: wrap;
  gap: var(--space-xs);
  margin-block-end: var(--space-md);
}

.filter[aria-pressed='true'] {
  background: var(--color-selected);
}

:where(.catalog) h2 {
  @include type.text-style(section);

  margin-block: 0 var(--space-sm);
}

:where(.catalog) ul {
  margin: 0;
  padding: 0;
  list-style: none;
}

.skeletons {
  display: grid;
  gap: var(--space-md);
  padding-block: var(--space-md);
}

.like[aria-pressed='true'] svg {
  fill: currentcolor;
}

.empty {
  display: grid;
  justify-items: center;
  gap: var(--space-sm);
  padding: var(--space-xl);

  @include type.text-align-center;

  color: var(--color-text-secondary);
}

.empty svg {
  color: var(--color-accent);
}

.feedback {
  margin: var(--space-sm);
  color: var(--color-text-secondary);
}

.error {
  color: var(--color-error);
}
</style>
