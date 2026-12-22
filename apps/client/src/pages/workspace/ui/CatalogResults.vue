<script setup lang="ts">
import type { PlaybackTrack } from '../../../entities/playback-queue'
import type { CollectionCache } from '../../../shared/collections'
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { CatalogDestination, CatalogFilter, CatalogNavigationDestination, CatalogSearchEntry, CatalogTrack, CatalogView, DiscoveryDestination, DiscoveryRequest, DiscoveryResult, DownloadItem } from '../../../shared/platform'
import type { QueuedDownload } from '../../../shared/platform/downloads'
import { Music2 } from '@lucide/vue'
import { computed, onScopeDispose, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { artistDestination, CatalogMediaCard } from '../../../entities/catalog-entry'
import { catalogPlaybackSelection, catalogPlaybackTracks } from '../../../entities/playback-queue'
import { DiscoveryResults, ExternalSearchPanel, releaseCardKey, useAlbumDownloadQueue, useArtistReleaseVisibility, useCatalogDiscovery, useUnifiedMetadata } from '../../../features/discover-music'
import { CollectionDownloadButton, CollectionTrackDownload, TrackDownloadButton, usePriorityDownloadRows } from '../../../features/manage-downloads'
import { collectionReads, enforceCollectionSize, isCollectionLimit, walkPages } from '../../../shared/collections'
import { readCatalogPage } from '../../../shared/platform'
import { notify, UiButton, UiCollectionActions, UiMediaSlider, UiSkeleton, UiTrackList, UiTrackListSkeleton } from '../../../shared/ui'
import { useArtistDownloadCollection } from '../model/useArtistDownloadCollection'
import { useArtistPopular } from '../model/useArtistPopular'
import { useCanonicalArtistRoute } from '../model/useCanonicalArtistRoute'
import { useDiscoveryArtistCatalog } from '../model/useDiscoveryArtistCatalog'
import ArtistDownloadedCollection from './ArtistDownloadedCollection.vue'
import CatalogPageActionsMenu from './CatalogPageActionsMenu.vue'
import CatalogTrackRows from './CatalogTrackRows.vue'
import DeviceCatalogNotice from './DeviceCatalogNotice.vue'
import DiscoveryUnavailable from './DiscoveryUnavailable.vue'
import FollowArtistButton from './FollowArtistButton.vue'
import LocalCatalogContext from './LocalCatalogContext.vue'
import LocalCatalogTrackRows from './LocalCatalogTrackRows.vue'
import SavedAlbumButton from './SavedAlbumButton.vue'

const props = defineProps<{
  view: CatalogView
  discoverySnapshots: CollectionCache<string, DiscoveryResult>
  items: CatalogSearchEntry[]
  cursor: string | null
  cached: boolean
  deviceSnapshot?: boolean
  loading: boolean
  refreshing?: boolean
  error?: keyof Messages
  suggestedQuery?: string
  likeSaving: boolean
  likeState: (track: CatalogTrack) => CatalogTrack['like']
  likesPending: boolean
  likeError?: keyof Messages
  canAddToPlaylist: boolean
  playlists?: { id: string; title: string }[]
  sourcePlayback: boolean
  audioBusy: boolean
  canEditArtwork?: boolean
  canMergeArtistReleases?: boolean
  releaseVisibilityProfile?: string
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
const emit = defineEmits<{ correctSearch: [query: string]; filter: [value?: CatalogFilter]; more: []; enqueue: [recording: CatalogTrack]; addToPlaylist: [recording: CatalogTrack]; toggleLike: [recording: CatalogTrack]; playContext: [tracks: PlaybackTrack[], index: number, shuffled?: boolean]; collectionSubtitle: [subtitle: string, artists?: (CatalogDestination | DiscoveryDestination)[]]; collectionArtwork: [destination: DiscoveryDestination, artwork: string]; download: [recording: CatalogTrack]; removeDownload: [item: DownloadItem]; published: []; openCatalog: [destination: CatalogNavigationDestination]; albumChanged: []; artistChanged: []; editArtwork: []; editArtist: []; editAlbum: []; createRecording: []; radio: [artistId: string]; discoveryRadio: [providerId: string] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const albumDownloads = useAlbumDownloadQueue()
const matched = ref<CatalogTrack[]>([])
const resolvedSeed = ref(new Map<string, CatalogTrack>())
const onlineActions = ref(false)
watch(() => props.searchRevision, () => { onlineActions.value = false })
const permittedQuery = ref<string>()
const searchTerm = computed(() => props.view.kind === 'search' ? props.view.query : undefined)
const online = ref(navigator.onLine)
const rawSearch = ref(false)
const refreshNetwork = () => {
  online.value = navigator.onLine
  if (!online.value) { permittedQuery.value = undefined; onlineActions.value = false; rawSearch.value = false }
}
window.addEventListener('online', refreshNetwork)
window.addEventListener('offline', refreshNetwork)
onScopeDispose(() => {
  window.removeEventListener('online', refreshNetwork)
  window.removeEventListener('offline', refreshNetwork)
})
// Catalog results from the device and server metadata are independent reads.
watch([online, searchTerm], ([connected, query], _, onCleanup) => {
  permittedQuery.value = undefined
  if (!connected || !query) return
  const timer = setTimeout(() => { if (navigator.onLine) permittedQuery.value = query }, 250)
  onCleanup(() => clearTimeout(timer))
}, { immediate: true, flush: 'post' })
const networkPermitted = computed(() => !!searchTerm.value && permittedQuery.value === searchTerm.value && online.value)
const discoveryRequest = computed<DiscoveryRequest | undefined>(() => props.view.kind === 'search'
  ? networkPermitted.value ? { q: props.view.query } : undefined
  : props.view.kind === 'discovery' ? { scope: props.view.scope, id: props.view.id }
  : props.view.kind === 'artist' && online.value ? { scope: 'artist', id: props.view.id } : undefined)
const discoveryResults = ref<InstanceType<typeof DiscoveryResults>>()
const releaseActions = computed(() => discoveryResults.value?.releaseActions)
const discographyEditRevision = ref(0)
const { result: discovery, loading: discoveryLoading, failed: discoveryFailed, limited: discoveryLimited, load: loadDiscovery } = useCatalogDiscovery(() => discoveryRequest.value, () => props.searchRevision + discographyEditRevision.value, () => props.discoverySnapshots)
const visibilityScope = computed(() => props.releaseVisibilityProfile && !props.cached && online.value && props.view.kind === 'artist'
  ? { artistId: props.view.id, profile: props.releaseVisibilityProfile }
  : undefined)
const visibility = useArtistReleaseVisibility(visibilityScope)
watch(discovery, () => { void visibility.load() })
const mergeArtistId = computed(() => props.canMergeArtistReleases && !props.cached && online.value && props.view.kind === 'artist' ? props.view.id : undefined)
useCanonicalArtistRoute(() => props.view, () => discovery.value)
const externalArtistSourceId = computed(() => {
  const view = props.view
  if (view.kind !== 'discovery' || view.scope !== 'artist') return
  return discovery.value?.artists.some(artist => artist.id === view.id) ? view.id : undefined
})
const { entries: discoveryArtistEntries, loading: artistReleasesLoading } = useDiscoveryArtistCatalog(() => props.view, () => props.libraryRevision)
const discoveryAlbum = computed(() => {
  const view = props.view
  if (view.kind !== 'discovery' || view.scope !== 'release') return false
  return discovery.value?.albums.some(album => album.id === view.id && album.release_type === 'album') ?? false
})
const emptyDiscovery: DiscoveryResult = { artists: [], albums: [], tracks: [], partial: false, next_offset: null }
const unifiedQuery = computed(() => networkPermitted.value ? searchTerm.value : undefined)
const { items: metadataItems, loading: metadataLoading, failed: metadataFailed, more: metadataMore, load: loadMetadata } = useUnifiedMetadata(() => unifiedQuery.value, () => props.searchRevision)
const discoverySearchFailed = computed(() => discoveryFailed.value || (!discoveryLoading.value && discovery.value?.partial === true))
const providerSearchFailed = computed(() => discoverySearchFailed.value || metadataFailed.value)
function retrySearchSources() {
  if (discoverySearchFailed.value) void loadDiscovery()
  if (metadataFailed.value) void loadMetadata()
}
const externalQuery = computed(() => props.sourcePlayback && networkPermitted.value ? searchTerm.value : undefined)
const showExternal = computed(() => Boolean(rawSearch.value && externalQuery.value && props.view.kind === 'search'
  && (!props.view.filter || props.view.filter === 'recording')))
const onlineSearchPending = computed(() => Boolean(searchTerm.value && online.value && !networkPermitted.value))
// Publish the first page only when all catalog searches settle, including
// the debounce. Subsequent pagination keeps the already published results.
const searchPublished = ref(false)
const initialSearchPending = computed(() => Boolean(searchTerm.value && !searchPublished.value))
watch([searchTerm, online, () => props.searchRevision], () => { searchPublished.value = false }, { flush: 'sync' })
watch([searchTerm, onlineSearchPending, discoveryLoading, metadataLoading, () => props.loading, () => props.refreshing, searchPublished], () => {
  if (searchTerm.value && !searchPublished.value && !onlineSearchPending.value && !discoveryLoading.value
    && !metadataLoading.value && !props.loading && !props.refreshing) searchPublished.value = true
}, { immediate: true, flush: 'post' })
watch([searchTerm, () => props.view.kind === 'local_entity' ? [props.view.id, props.view.scope].join(':') : undefined, () => props.searchRevision], () => { rawSearch.value = false; resolvedSeed.value.clear() }, { flush: 'sync' })
watch([externalQuery, () => props.searchRevision], () => { matched.value = [] }, { flush: 'sync' })

const mergedItems = computed(() => {
  if (props.view.kind === 'release') return props.items
  const seen = new Set<string>()
  const entries: CatalogSearchEntry[] = []
  for (const source of props.items) {
    const materialized = source.kind === 'catalog_only' ? resolvedSeed.value.get(source.entry.external_id) : undefined
    const item = materialized ? { kind: 'recording' as const, recording: materialized } : source
    const key = item.kind === 'recording' ? `track-${item.recording.id}` : item.kind === 'artist' ? `artist-${item.artist.id}` : item.kind === 'release' ? `release-${item.release.id}` : `seed:${item.entry.entity}:${item.entry.external_id}`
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
const linkedArtist = computed(() => props.view.kind === 'local_entity' && !!props.view.linkedArtist)
const releaseView = computed(() => props.view.kind === 'release'
  || ((props.view.kind === 'local_entity' || props.view.kind === 'discovery') && props.view.scope === 'release'))
const artistView = computed(() => props.view.kind === 'artist' || (props.view.kind === 'discovery' && props.view.scope === 'artist'))
const artistEntries = computed(() => mergedItems.value.filter(item => item.kind === 'artist'))
const releaseEntries = computed(() => mergedItems.value.filter(item => item.kind === 'release'))
const seedTracks = computed(() => mergedItems.value.flatMap(item => item.kind === 'catalog_only' && item.entry.entity === 'recording' ? [item.entry] : []))
const seedAlbums = computed(() => mergedItems.value.flatMap(item => item.kind === 'catalog_only' && item.entry.entity === 'release' ? [item.entry] : []))
const trackEntries = computed(() => mergedItems.value.filter(item => item.kind === 'recording'))
const downloaded = useArtistDownloadCollection(() => props.view, () => discovery.value, () => trackEntries.value, () => props.downloadItems)
// The catalog and provider reads settle independently. Commit the artist
// sections together, even when the faster read has no popular tracks.
const artistPending = computed(() => artistView.value && (discoveryLoading.value || artistReleasesLoading.value
  || (props.view.kind === 'artist' && (props.loading || props.refreshing))
  || (!!visibilityScope.value && !visibility.ready.value && !visibility.problem.value)))
const artistTracksLoading = computed(() => props.view.kind === 'artist' && artistPending.value)
const expanded = ref(false)
watch(() => props.view, () => { expanded.value = false })
const { artistTracks, popularDiscovery, showGroupPopular, artistQueue } = useArtistPopular({
  canonical: () => props.view.kind === 'artist', settling: () => artistPending.value,
  local: () => trackEntries.value, discovery: () => discovery.value,
  releases: () => releaseEntries.value, visibility: () => visibilityScope.value ? visibility : undefined,
  localOnly: () => Boolean(props.deviceSnapshot), downloaded: () => props.downloadedIds,
})
function playArtistPopular(shuffled: boolean) {
  if (artistQueue.value.length && props.sourcePlayback && !props.audioBusy) emit('playContext', artistQueue.value, 0, shuffled)
}
const visibleTracks = computed(() => props.view.kind === 'artist'
  ? artistTracks.value.slice(0, expanded.value ? 10 : 5)
  : trackEntries.value)
const collectionBusy = ref(false)
let playbackRead: AbortController | undefined
function stopPlaybackRead() { playbackRead?.abort() }
watch(() => props.view, stopPlaybackRead, { flush: 'sync' })
onScopeDispose(stopPlaybackRead)
const albumTracks = computed(() => trackEntries.value.map(item => item.recording))
const albumDownloadCount = computed(() => albumTracks.value.filter(track => props.downloadedIds?.has(track.id)).length)
const albumTrackTotal = computed(() => props.cursor || props.loading || props.error ? undefined : albumTracks.value.length)
const albumDownloaded = computed(() => albumDownloadCount.value > 0 && albumDownloadCount.value === albumTrackTotal.value)
watch([() => props.view, trackEntries, releaseEntries, () => props.cursor, discovery, artistPending], () => {
  if (props.view.kind === 'release') {
    const list = albumTracks.value
    const credits = props.view.artistCredits ?? []
    const trackArtists = [...new Map(list.flatMap(track => track.artists).map(artist => [artist.id, artist])).values()]
    const matching = trackArtists.filter(artist => props.view.kind === 'release' && props.view.artist === artist.name)
    const artists = (credits.length ? credits : matching.length === 1 ? matching : []).map(artistDestination)
    const parts = [artists.length ? undefined : props.view.artist, props.view.year]
    if (!props.cursor && list.length) {
      parts.push(t('playlistItemCount', { count: list.length }))
      if (list.every(track => track.duration_ms != null)) {
        const ms = list.reduce((sum, track) => sum + (track.duration_ms ?? 0), 0)
        parts.push(t('collectionDuration', { hours: Math.floor(ms / 3600000), minutes: Math.floor(ms / 60000) % 60 }))
      }
    }
    emit('collectionSubtitle', parts.filter(Boolean).join(' · '), artists)
  } else if (props.view.kind === 'artist') {
    const known = new Set(releaseEntries.value.map(({ release }) => releaseCardKey(release.discovery_id ?? release.id, discovery.value?.release_card_aliases)))
    emit('collectionSubtitle', !artistPending.value && !props.cursor && !discovery.value?.partial ? t('collectionReleases', { count: new Set([...known, ...(discovery.value?.albums ?? []).map(album => album.id)]).size }) : '')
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
      await albumDownloads?.enqueuePages(entries(list), props.cursor, async (cursor, signal) => {
        const page = await collectionReads.read(native => readCatalogPage(view, cursor, false, native), { signal })
        return { entries: entries(page.items.flatMap(item => item.kind === 'recording' ? [item.recording] : [])), next: page.next_cursor }
      }, reason => notify.error(t(isCollectionLimit(reason) ? 'collectionLimitReached' : 'catalogUnavailable')), { id: `album:${view.id}`, title: view.title })
      return
    }
    const control = new AbortController()
    playbackRead = control
    if (props.cursor !== null) {
      await walkPages<string | null>(props.cursor, async (next, signal) => {
        const page = await collectionReads.read(native => readCatalogPage(view, next, false, native), { signal })
        const additions = page.items.flatMap(item => item.kind === 'recording' ? [item.recording] : [])
        enforceCollectionSize(list.length + additions.length)
        list.push(...additions)
        return page.next_cursor
      }, { signal: control.signal, active: () => props.view === view })
    }
    if (props.view !== view || !list.length) return
    emit('playContext', catalogPlaybackTracks(list), 0, action === 'shuffle')
  } catch (reason) {
    if (!playbackRead?.signal.aborted && props.view === view) notify.error(t(isCollectionLimit(reason) ? 'collectionLimitReached' : 'catalogUnavailable'))
  } finally {
    playbackRead = undefined
    collectionBusy.value = false
  }
}

const matchedIds = computed(() => new Set(matched.value.map(track => track.id)))
function play(index: number) {
  const tracks = (props.view.kind === 'artist' ? artistTracks.value : trackEntries.value).map(item => item.recording)
  const selection = catalogPlaybackSelection(tracks, index, props.deviceSnapshot ? props.downloadedIds ?? new Set<string>() : undefined)
  if (selection) emit('playContext', catalogPlaybackTracks(selection.tracks, { localOnly: props.deviceSnapshot }), selection.index)
}

const filters = [
  { value: undefined, label: 'catalogAll' },
  { value: 'recording', label: 'catalogRecordings' },
  { value: 'artist', label: 'catalogArtists' },
  { value: 'release', label: 'catalogReleases' },
] as const
</script>

<template>
  <ArtistDownloadedCollection
    v-if="downloaded.open.value" :class="$style.catalog" :rows="downloaded.rows.value" :playing="playing"
    :active-recording-id="activeRecordingId" :source-playback="sourcePlayback" :audio-busy="audioBusy"
    @play="(tracks, index, shuffled) => $emit('playContext', tracks, index, shuffled)" @open="$emit('openCatalog', $event)"
  />
  <section v-else :class="$style.catalog" :aria-label="'title' in view ? view.title : t(view.kind === 'search' ? 'catalogResults' : view.kind === 'liked' ? 'libraryLikedTracks' : 'catalogRecent')" :aria-busy="loading || artistPending || initialSearchPending">
    <DeviceCatalogNotice
      v-if="!initialSearchPending && deviceSnapshot && view.kind !== 'local_entity' && seedTracks.length && online && !onlineActions" @enable="onlineActions = true"
    />
    <p v-if="!initialSearchPending && discoveryLimited" role="status">
      {{ t('collectionLimitReached') }}
    </p>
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
      v-if="view.kind === 'artist'" :playable="sourcePlayback && (artistPending || artistQueue.length > 0)" :busy="audioBusy || artistPending"
      @play="playArtistPopular"
    >
      <FollowArtistButton :key="view.id" :artist-id="view.id" :title="view.title" :library-revision="libraryRevision" @changed="$emit('artistChanged')" />
      <CatalogPageActionsMenu
        :key="view.id" :title="view.title" :artist-id="view.id" :offline="cached"
        :radio="sourcePlayback && !cached" :busy="audioBusy" :artwork="canEditArtwork"
        :edit-artist="canEditArtwork" :edit-releases="releaseActions?.canEditReleases" @artist="$emit('editArtist')"
        @radio="$emit('radio', view.id)" @artwork="$emit('editArtwork')"
        @release-edit="releaseActions?.openReleaseEdit()"
      />
    </UiCollectionActions>
    <UiCollectionActions v-if="view.kind === 'release'" :playable="sourcePlayback && albumTracks.length > 0" :busy="audioBusy || loading || collectionBusy" @play="shuffled => albumAction(shuffled ? 'shuffle' : 'play')">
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
      <CatalogPageActionsMenu v-if="canEditArtwork" :title="view.title" create-recording edit-album artwork @album="$emit('editAlbum')" @recording="$emit('createRecording')" @artwork="$emit('editArtwork')" />
    </UiCollectionActions>
    <p v-if="likesPending && view.kind !== 'liked'" role="status" :class="$style.feedback">
      {{ t('likesPending') }}
    </p>
    <LocalCatalogContext
      v-if="view.kind === 'local_entity'" :view="view" :albums="seedAlbums" :cached="cached" :revision="searchRevision"
      :downloads="downloadItems" :library-revision="libraryRevision" :can-enable-server-actions="!!deviceSnapshot && !!seedTracks.length && online && !onlineActions" @open="$emit('openCatalog', $event)" @enable-server-actions="onlineActions = true"
    />
    <UiMediaSlider
      v-if="!linkedArtist && view.kind !== 'search' && artistEntries.length" :title="t('catalogArtists')" size="artist"
      :previous-label="t('carouselPrevious')" :next-label="t('carouselNext')"
    >
      <CatalogMediaCard v-for="item in artistEntries" :key="item.artist.id" :entry="item" @open="$emit('openCatalog', $event)" />
    </UiMediaSlider>
    <UiMediaSlider
      v-if="!linkedArtist && view.kind !== 'artist' && view.kind !== 'search' && releaseEntries.length" :title="t('catalogReleases')"
      :previous-label="t('carouselPrevious')" :next-label="t('carouselNext')"
    >
      <CatalogMediaCard v-for="item in releaseEntries" :key="item.release.id" :entry="item" @open="$emit('openCatalog', $event)" />
    </UiMediaSlider>
    <template v-if="artistTracksLoading">
      <h2>{{ t('artistPopularTracks') }}</h2>
      <UiTrackListSkeleton hide-header />
      <UiButton variant="ghost" disabled aria-hidden="true">
        <UiSkeleton :class="$style['toggle-line']" />
      </UiButton>
    </template>
    <h2 v-else-if="!linkedArtist && ['artist', 'release', 'local_entity'].includes(view.kind) && (visibleTracks.length || seedTracks.length)">
      {{ t(view.kind === 'artist' ? 'artistPopularTracks' : 'catalogRecordings') }}
    </h2>
    <UiTrackList v-if="!artistPending && !linkedArtist && view.kind !== 'search' && (visibleTracks.length || (view.kind === 'local_entity' && seedTracks.length))" :hide-header="view.kind === 'artist'" :hide-album="releaseView">
      <CatalogTrackRows
        :visible-tracks="visibleTracks" :device-snapshot="deviceSnapshot" :local-entity="view.kind === 'local_entity'" :album="view.kind === 'release' || (view.kind === 'local_entity' && view.scope === 'release') ? view.title : undefined"
        :destination="view.kind === 'release' ? view : undefined" :download-items="downloadItems"
        :playing="playing" :active-recording-id="activeRecordingId" :source-playback="sourcePlayback"
        :audio-busy="audioBusy" :audio-resolving="audioResolving" :like-saving="likeSaving" :like-state="likeState" :likes-pending="likesPending"
        :downloaded-ids="downloadedIds" :pending-ids="pendingIds" :download-busy="downloadBusy" :matched-ids="matchedIds"
        @play="play" @open-catalog="$emit('openCatalog', $event)" @toggle-like="$emit('toggleLike', $event)" @download="$emit('download', $event)"
      />
      <LocalCatalogTrackRows
        v-if="view.kind === 'local_entity'" :key="view.id" :items="seedTracks" :start="visibleTracks.length" unknown-position
        :show-details="view.scope !== 'recording'" :active="sourcePlayback && (!cached || (deviceSnapshot && onlineActions && online)) && !audioBusy" :revision="searchRevision" :can-add="canAddToPlaylist"
        @resolved="(id, recording) => resolvedSeed.set(id, recording)" @open="$emit('openCatalog', $event)"
        @play="recording => $emit('playContext', [{ kind: 'catalog', recording }], 0)"
        @like="$emit('toggleLike', $event)" @download="recording => { if (!downloadedIds?.has(recording.id)) $emit('download', recording) }" @playlist="$emit('addToPlaylist', $event)"
      />
    </UiTrackList>
    <UiButton
      v-if="view.kind === 'artist' && !artistPending && artistTracks.length > 5" variant="ghost"
      :aria-expanded="expanded" @click="expanded = !expanded"
    >
      {{ t(expanded ? 'artistShowLess' : 'artistShowAll') }}
    </UiButton>
    <DiscoveryResults
      v-if="!initialSearchPending && (discovery || view.kind === 'search' || artistView)" ref="discoveryResults" :result="artistPending ? emptyDiscovery : discovery ?? emptyDiscovery" :filter="view.kind === 'search' ? view.filter : undefined"
      :merge-artist-id="mergeArtistId" :visibility-scope="visibilityScope" :visibility="visibility" :artist-popular="view.kind === 'artist' ? popularDiscovery : undefined" :artist-downloaded-count="downloaded.rows.value.length" :search="view.kind === 'search'" :local-artist="view.kind === 'artist'" :grouped-artist="showGroupPopular" :local-entries="artistPending ? [] : view.kind === 'search' || view.kind === 'artist' ? mergedItems : discoveryArtistEntries"
      :metadata-items="metadataItems" :metadata-loading="metadataLoading" :metadata-more="metadataMore"
      :destination="view.kind === 'discovery' ? view : undefined" :revision="searchRevision" :library-revision="libraryRevision" :like-saving="likeSaving" :local-tracks="trackEntries.map(item => item.recording)" :download-items="downloadItems" :prioritize-downloads="usePriorityDownloadRows" :queued-downloads="queuedDownloads" :download-busy="downloadBusy"
      :audio-busy="audioBusy" :source-playback="sourcePlayback" :loading="artistPending || discoveryLoading" :releases-loading="artistPending" :hide-tracks="showExternal || (view.kind === 'artist' && !showGroupPopular)" :active-track-key="activeTrackKey" :playing="playing"
      :audio-resolving="audioResolving"
      @open="$emit('openCatalog', $event)" @more="loadDiscovery(true)" @more-metadata="loadMetadata(true)" @releases-merged="discographyEditRevision++" @artist-downloaded="downloaded.show" @saved="$emit('published')" @toggle-like="$emit('toggleLike', $event)" @remove-download="$emit('removeDownload', $event)"
      @play-context="(tracks, index, shuffled) => $emit('playContext', tracks, index, shuffled)" @collection-subtitle="(subtitle, artists) => $emit('collectionSubtitle', subtitle, artists)"
      @collection-artwork="(destination, artwork) => $emit('collectionArtwork', destination, artwork)"
    >
      <template v-if="view.kind === 'search' && visibleTracks.length" #local-tracks="{ play: playLocal }">
        <CatalogTrackRows
          :visible-tracks="visibleTracks" :device-snapshot="deviceSnapshot" :download-items="downloadItems"
          :playing="playing" :active-recording-id="activeRecordingId" :source-playback="sourcePlayback"
          :audio-busy="audioBusy" :audio-resolving="audioResolving" :like-saving="likeSaving" :like-state="likeState" :likes-pending="likesPending"
          :downloaded-ids="downloadedIds" :pending-ids="pendingIds" :download-busy="downloadBusy" :matched-ids="matchedIds"
          @play="deviceSnapshot ? play($event) : playLocal($event)" @open-catalog="$emit('openCatalog', $event)" @toggle-like="$emit('toggleLike', $event)" @download="$emit('download', $event)"
        />
      </template>
      <template v-if="view.kind === 'search' && seedTracks.length" #seed-tracks>
        <LocalCatalogTrackRows
          :key="JSON.stringify(view)" :items="seedTracks" :start="visibleTracks.length" :active="sourcePlayback && (!cached || (deviceSnapshot && onlineActions && online)) && !audioBusy"
          :revision="searchRevision" :can-add="canAddToPlaylist" show-details @open="$emit('openCatalog', $event)"
          @resolved="(id, recording) => resolvedSeed.set(id, recording)"
          @play="recording => $emit('playContext', [{ kind: 'catalog', recording }], 0)"
          @like="$emit('toggleLike', $event)" @download="recording => { if (!downloadedIds?.has(recording.id)) $emit('download', recording) }" @playlist="$emit('addToPlaylist', $event)"
        />
      </template>
      <template #artist-actions>
        <FollowArtistButton
          v-if="view.kind === 'discovery' && view.scope === 'artist'" :key="view.id" :artist-id="view.id"
          :title="view.title" discovery :library-revision="libraryRevision" @changed="$emit('artistChanged')"
        />
        <CatalogPageActionsMenu
          v-if="view.kind === 'discovery' && view.scope === 'artist'" :key="view.id"
          :title="view.title" :artist-id="view.id" discovery :offline="cached" :source-artist-id="externalArtistSourceId"
          :radio="sourcePlayback && !cached" :busy="audioBusy" :artwork="canEditArtwork"
          :edit-artist="canEditArtwork" @artist="$emit('editArtist')" @radio="$emit('discoveryRadio', view.id)" @artwork="$emit('editArtwork')"
        />
      </template>
      <template #album-actions>
        <SavedAlbumButton
          v-if="view.kind === 'discovery' && view.scope === 'release' && discoveryAlbum"
          :key="view.id" :group-id="view.id" discovery :library-revision="libraryRevision" @changed="$emit('albumChanged')"
        />
        <CatalogPageActionsMenu
          v-if="view.kind === 'discovery' && view.scope === 'release' && canEditArtwork"
          :title="view.title" artwork @artwork="$emit('editArtwork')"
        />
      </template>
      <template #album-download="{ model, download, cancel }">
        <CollectionDownloadButton v-bind="model" @download="download" @cancel="cancel" />
      </template>
      <template #track-download="{ title, state, download }">
        <CollectionTrackDownload :title="title" :state="state" @download="download" />
      </template>
    </DiscoveryResults>
    <DiscoveryUnavailable
      v-if="!artistPending && discoveryFailed && view.kind === 'discovery'" :artist="view.scope === 'artist' ? view : undefined" :has-content="!!(discoveryArtistEntries.length || visibleTracks.length || discovery?.albums.length || discovery?.tracks.length)"
      @retry="loadDiscovery()" @open="$emit('openCatalog', $event)"
    />
    <div v-if="!initialSearchPending && view.kind === 'search' && providerSearchFailed" role="status" :class="$style.feedback">
      {{ t('discoveryPartial') }}
      <UiButton variant="ghost" @click="retrySearchSources()">
        {{ t('authRetry') }}
      </UiButton>
    </div>
    <UiButton v-if="!initialSearchPending && !loading && view.kind === 'search' && suggestedQuery && suggestedQuery !== view.query" variant="soft" @click="$emit('correctSearch', suggestedQuery)">
      {{ t('catalogSuggestedQuery', { query: suggestedQuery }) }}
    </UiButton>
    <UiButton v-if="!initialSearchPending && externalQuery && !rawSearch && view.kind === 'search' && (!view.filter || view.filter === 'recording')" id="search-audio-files" variant="ghost" @click="rawSearch = true">
      {{ t('discoverySearchFiles') }}
    </UiButton>
    <UiButton v-if="!initialSearchPending && showExternal" variant="ghost" @click="rawSearch = false">
      {{ t('catalogResults') }}
    </UiButton>
    <UiTrackListSkeleton v-if="initialSearchPending || (view.kind !== 'search' && !linkedArtist && !artistView && (loading || discoveryLoading) && !mergedItems.length && !discovery)" :hide-album="releaseView" />
    <p v-if="!initialSearchPending && !artistPending && !linkedArtist && !mergedItems.length && !discoveryArtistEntries.length && !showExternal && !loading && !onlineSearchPending && !error && !discoveryLoading && !discoveryFailed && !providerSearchFailed && !metadataLoading && !metadataItems.length && !discovery?.artists.length && !discovery?.albums.length && !discovery?.tracks.length" :class="$style.empty" role="status">
      <Music2 :size="28" aria-hidden="true" />
      {{ t(view.kind === 'search' ? 'catalogNoMatches' : view.kind === 'liked' ? 'likedTracksEmpty' : 'catalogEmpty') }}
    </p>
    <p v-if="!initialSearchPending && error && !linkedArtist" role="alert" :class="[$style.feedback, $style.error]">
      {{ t(error) }}
    </p>
    <p v-if="likeError" role="alert" :class="[$style.feedback, $style.error]">
      {{ t(likeError) }}
    </p>
    <UiButton
      v-if="!initialSearchPending && !linkedArtist && ((cursor && !['release', 'liked'].includes(view.kind)) || (error && error !== 'catalogInvalidQuery'))"
      id="catalog-more"
      variant="ghost"
      :disabled="loading || refreshing"
      @click="$emit('more')"
    >
      {{ t(error ? 'authRetry' : 'catalogMore') }}
    </UiButton>
    <ExternalSearchPanel
      v-if="!initialSearchPending && externalQuery && rawSearch"
      v-show="showExternal"
      :query="externalQuery" :revision="searchRevision" :audio-busy="audioBusy" :download-items="downloadItems" :queued-downloads="queuedDownloads" :download-busy="downloadBusy" :active-track-key="activeTrackKey" :playing="playing"
      :playlists="playlists"
      :catalog-empty="!mergedItems.length" :catalog-loading="loading" :catalog-failed="Boolean(error)"
      @matches="matched = $event" @remove-download="$emit('removeDownload', $event)"
      @play-context="(tracks, index) => $emit('playContext', tracks, index)"
      @saved="$emit('published')"
    >
      <template #track-download="{ model, download }">
        <TrackDownloadButton v-bind="model" row compact @download="download" />
      </template>
    </ExternalSearchPanel>
  </section>
</template>

<style module lang="scss" src="./CatalogResults.module.scss" />
