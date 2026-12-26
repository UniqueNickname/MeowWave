<script setup lang="ts">
import type { PlaybackTrack } from '../../../entities/playback-queue'
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { CatalogFilter, CatalogNavigationDestination, CatalogSearchEntry, CatalogTrack, DiscoveryDestination, DiscoveryResult, DiscoveryTrack, DownloadItem, MetadataCandidate } from '../../../shared/platform'
import type { QueuedDownload } from '../../../shared/platform/downloads'
import type { ArtistReleaseVisibility, ArtistVisibilityScope } from '../model/useArtistReleaseVisibility'
import { Heart } from '@lucide/vue'
import { computed, nextTick, onScopeDispose, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { CatalogMediaCard } from '../../../entities/catalog-entry'
import { catalogPlaybackTracks, playbackTrackKey, resolveCreditDestinations, TrackMenuButton, trackMenuTarget, usePlaybackLikes, useVisibleDiscoveryCredits } from '../../../entities/playback-queue'
import { collectionReads, enforceCollectionSize, isCollectionLimit, walkPages } from '../../../shared/collections'
import { discoverCatalog  } from '../../../shared/platform'
import { queueDiscoveryLike } from '../../../shared/platform/catalog'
import { isPendingDownload } from '../../../shared/platform/downloads'
import { notify, UiAlbumCard, UiArtistCard, UiButton, UiCollectionActions, UiIconButton, UiMediaSlider, UiSkeleton, UiTrackList, UiTrackListSkeleton, UiTrackRow } from '../../../shared/ui'
import { useAlbumDownloadQueue } from '../model/albumDownloadQueue'
import { artistProvider, artistSources, discoveryArtistDestination } from '../model/discoveryArtist'
import { discoveryDownloadState } from '../model/discoveryDownloadRows'
import { matchesLocalRecording } from '../model/recordingIdentity'
import { directReleaseDownload, releasePeerDownload, releasePlayback } from '../model/releaseDownloadProof'
import { submitDiscoveryAction } from '../model/submitDiscoveryAction'
import { canonicalLocalArtists, discographyEvidenceAlbums, uniqueLocalReleaseCards, unmatchedDiscoveryAlbums, unmatchedDiscoveryArtists, unmatchedMetadataReleases, unmatchedMetadataTracks } from '../model/unifiedCatalog'
import { useDiscographyEvidence } from '../model/useDiscographyEvidence'
import { useDiscoveryArtwork } from '../model/useDiscoveryArtwork'
import { useMetadataReleaseAction } from '../model/useMetadataReleaseAction'
import ArtistDiscography from './ArtistDiscography.vue'
import CatalogSearchSkeleton from './CatalogSearchSkeleton.vue'

const props = defineProps<{
  result: DiscoveryResult
  search?: boolean
  localArtist?: boolean
  artistKey?: string
  artistActionsTarget?: HTMLElement | null
  artistMore?: boolean | 'retry'
  groupedArtist?: boolean
  mergeArtistId?: string
  visibilityScope?: ArtistVisibilityScope
  visibility?: ArtistReleaseVisibility
  artistPopular?: DiscoveryTrack[]
  artistDownloadedCount?: number
  localEntries?: CatalogSearchEntry[]
  metadataItems?: MetadataCandidate[]
  metadataLoading?: boolean
  filter?: CatalogFilter
  destination?: DiscoveryDestination
  revision: number
  libraryRevision?: number
  likeSaving: boolean
  localTracks: CatalogTrack[]
  audioBusy: boolean
  audioResolving?: boolean
  sourcePlayback: boolean
  loading: boolean
  releasesLoading?: boolean
  hideTracks?: boolean
  activeTrackKey?: string
  playing?: boolean
  downloadItems?: DownloadItem[]
  prioritizeDownloads?: (resolve: (registry: DownloadItem[]) => string[]) => void
  queuedDownloads?: QueuedDownload[]
  downloadBusy?: boolean
}>()
const emit = defineEmits<{ artistDownloaded: []; open: [destination: CatalogNavigationDestination]; more: []; saved: []; releasesMerged: []; toggleLike: [recording: CatalogTrack]; removeDownload: [item: DownloadItem]; playContext: [tracks: PlaybackTrack[], index: number, shuffled?: boolean]; collectionSubtitle: [subtitle: string, artists?: DiscoveryDestination[]]; collectionArtwork: [destination: DiscoveryDestination, artwork: string] }>()
defineSlots<{
  'artist-actions': () => unknown
  'artist-popular': () => unknown
  'album-actions': () => unknown
  'local-tracks': (props: { play: (index: number) => void }) => unknown
  'album-download': (props: {
    model: { title: string; complete: boolean; count: number; total?: number; active?: boolean; downloading: boolean; disabled: boolean }
    download: () => void
    cancel: () => void
  }) => unknown
  'track-download': (props: {
    title: string
    state?: ReturnType<typeof discoveryDownloadState> & { readOnly?: boolean }
    download: () => void
  }) => unknown
}>()
const releaseActions = ref<InstanceType<typeof ArtistDiscography>>()
const artistTab = ref<'discography' | 'popular'>('discography')
const toolbarTarget = ref<HTMLElement>()
const searchExpanded = ref(false)
watch(() => props.artistKey, () => { artistTab.value = 'discography'; searchExpanded.value = false })
watch(artistTab, () => { searchExpanded.value = false })
async function focusArtistTab(value: 'discography' | 'popular') {
  artistTab.value = value
  await nextTick()
  document.getElementById(`artist-${value}-tab`)?.focus()
}
async function openReleaseEdit() {
  artistTab.value = 'discography'
  await nextTick()
  releaseActions.value?.openReleaseEdit()
}
defineExpose({ releaseActions, openReleaseEdit })

const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const artistHero = computed(() => {
  const destination = props.destination
  return destination?.scope === 'artist'
    ? props.result.artists.find(artist => artist.id === destination.id)?.artwork ?? destination.artwork
    : undefined
})
const { artwork, settledArtwork } = useDiscoveryArtwork(() => props.result, () => artistHero.value)
const headerArtwork = computed(() => {
  const destination = props.destination
  if (!destination) return undefined
  if (destination.scope === 'artist') {
    return settledArtwork(artistHero.value)
  }
  const album = props.result.albums.find(album => album.id === destination.id)
    ?? props.result.tracks.find(track => track.album?.id === destination.id)?.album
  return artwork(album?.artwork)
})
watch([() => props.destination?.scope, () => props.destination?.id, headerArtwork], () => {
  if (props.destination && headerArtwork.value) emit('collectionArtwork', props.destination, headerArtwork.value)
}, { immediate: true })
const busy = ref<string>()
const discoveryRoot = ref<HTMLElement>()
const likes = usePlaybackLikes()?.trackLikes
const collectionBusy = ref(false)
const albumDownloads = useAlbumDownloadQueue()
let generation = 0
let collectionPlaybackRead: AbortController | undefined

watch([() => props.revision, () => props.destination?.scope, () => props.destination?.id, () => likes?.profile()], () => {
  generation++
  collectionPlaybackRead?.abort()
  collectionBusy.value = false
  busy.value = undefined
})
onScopeDispose(() => { generation++; collectionPlaybackRead?.abort() })

const artistPage = computed(() => props.destination?.scope === 'artist' || props.groupedArtist)
const discography = computed(() => artistPage.value || props.localArtist)
const popularLoading = computed(() => artistPage.value && props.loading && !props.result.tracks.length)
const localArtists = computed(() => canonicalLocalArtists((props.localEntries ?? []).filter(entry => entry.kind === 'artist'), props.result.canonical_artists))
const localAlbums = computed(() => uniqueLocalReleaseCards(
  (props.localEntries ?? []).filter(entry => entry.kind === 'release'),
  props.result.release_card_aliases,
  discography.value || props.search ? props.result.albums : [],
))
const extraArtists = computed(() => unmatchedDiscoveryArtists(props.result.artists, localArtists.value.map(entry => entry.artist), props.result.canonical_artists))
const extraAlbums = computed(() => unmatchedDiscoveryAlbums(props.result.albums, localAlbums.value.map(entry => entry.release), props.result.release_card_aliases))
const releaseTracks = useDiscographyEvidence(
  () => artistPage.value ? props.destination?.id : undefined,
  () => discographyEvidenceAlbums(props.metadataItems ?? [], props.result.albums),
)
const metadataAlbums = computed(() => unmatchedMetadataReleases(
  props.metadataItems ?? [], localAlbums.value.map(entry => entry.release), props.result.albums, discography.value, releaseTracks.value,
))
const metadataTracks = computed(() => props.search && !props.hideTracks && (!props.filter || props.filter === 'recording') ? unmatchedMetadataTracks(props.metadataItems ?? [], props.localTracks, props.result.tracks) : [])
const { busy: metadataActionBusy, openRelease, playMetadata, openRecordingRelease } = useMetadataReleaseAction(() => props.revision,
  destination => emit('open', destination), recording => emit('playContext', [{ kind: 'catalog', recording }], 0), () => notify.error(t('musicPublishFailed')))
const artistLabels = computed(() => [...new Map((props.metadataItems ?? []).flatMap(item => item['artist-credit']).filter(credit => credit.artist?.id).map(credit => [credit.artist!.id, credit.name])).entries()].filter(([, name]) => ![...localArtists.value.map(entry => entry.artist.name), ...props.result.artists.map(artist => artist.name)].some(known => known.normalize('NFKC').toLowerCase() === name.normalize('NFKC').toLowerCase())))
const expanded = ref(false)
const popularCount = document.documentElement.hasAttribute('data-ambient-desktop') && window.matchMedia?.('(width > 100rem)').matches === true ? 8 : 5
watch([() => props.destination?.id, () => props.destination?.scope, () => props.revision], () => { expanded.value = false })
const tracks = computed(() => {
  if (props.hideTracks || (props.filter && props.filter !== 'recording')) return []
  if (props.destination?.scope === 'release') return props.result.tracks
  if (artistPage.value) return props.artistPopular ?? props.result.tracks.slice(0, 10)
  return props.result.tracks.filter(track => !props.localTracks.some(local => matchesLocalRecording(track, local)))
})

const visibleTracks = computed(() => artistPage.value && !expanded.value ? tracks.value.slice(0, popularCount) : tracks.value)
watch([visibleTracks, () => props.libraryRevision, () => likes?.profile()], ([rows]) => {
  likes?.loadDiscovery(rows.map(track => track.id))
}, { immediate: true })

function knownRecording(id: string) {
  const match = likes?.discoveryState(id)
  return match?.kind === 'known' ? match.recording : undefined
}

function isLiked(id: string) {
  return likes?.discoveryLike(id)?.active
}

function likeDisabled(id: string) {
  if (!likes?.discoveryFresh(id) || likes.discoveryPublicationPending(id)) return true
  const state = likes?.discoveryLike(id)
  if (state) return state.conflict || !knownRecording(id)
  return likes.discoveryState(id)?.kind === 'ambiguous'
}

const credits = useVisibleDiscoveryCredits(() => discoveryRoot.value, () => visibleTracks.value)
const unifiedAlbums = computed(() => [
  ...localAlbums.value.map(entry => ({ kind: 'local' as const, id: entry.release.id, title: entry.release.title, type: entry.release.type, date: entry.release.release_date, entry })),
  ...extraAlbums.value.map(album => ({ kind: 'discovery' as const, id: album.id, title: album.title, type: album.release_type, date: album.release_date, album })),
  ...metadataAlbums.value.map(album => ({ kind: 'metadata' as const, id: album.id, title: album.title, type: album.type, date: album.date, album })),
])

props.prioritizeDownloads?.((registry) => {
  if (!props.sourcePlayback) return []
  const rows = visibleTracks.value.slice(0, 64)
  const discovery = new Map<string, string>()
  for (const item of registry) {
    if (item.discovery_track_id) discovery.set(item.discovery_track_id, item.recording_id)
    for (const key of item.identity_keys ?? []) {
      if (key.startsWith('discovery:')) {
        const id = key.slice('discovery:'.length)
        if (!discovery.has(id)) discovery.set(id, item.recording_id)
      }
    }
  }
  return rows.flatMap((track) => {
    const peer = releasePeerDownload(props.destination?.scope === 'release' ? props.destination.id : undefined, props.result, track, registry)
    const id = discovery.get(track.id) ?? peer?.recording_id ?? knownRecording(track.id)?.id
      ?? props.localTracks.find(local => matchesLocalRecording(track, local))?.id
    return id ? [id] : []
  })
})

function directDownload(track: DiscoveryTrack) { return directReleaseDownload(props.destination?.scope === 'release' ? props.destination.id : undefined, track, props.downloadItems, knownRecording(track.id)?.id, props.localTracks) }
function peerDownload(track: DiscoveryTrack) { return releasePeerDownload(props.destination?.scope === 'release' ? props.destination.id : undefined, props.result, track, props.downloadItems) }
function downloaded(track: DiscoveryTrack) { return directDownload(track) ?? peerDownload(track) }
function playback(track: DiscoveryTrack) { return releasePlayback(track, directDownload(track) ? undefined : peerDownload(track), artwork(track.album?.artwork)) }

function pending(track: DiscoveryTrack) {
  const recordingId = knownRecording(track.id)?.id
  return albumDownloads?.pending({ kind: 'discovery', track })
    || props.queuedDownloads?.some(item => isPendingDownload(item)
      && (item.discovery_id === track.id || (recordingId !== undefined && item.recording_id === recordingId)))
}

function download(track: DiscoveryTrack) {
  const item = directDownload(track)
  if (item) emit('removeDownload', item)
  else if (!peerDownload(track) && !pending(track)) albumDownloads?.enqueueTrack({ kind: 'discovery', track })
}

const albumDownloadCount = computed(() => tracks.value.filter(track => downloaded(track)).length)
const albumTrackTotal = computed(() => !props.result.partial && props.result.next_offset === null ? tracks.value.length : undefined)
const albumDownloaded = computed(() => albumDownloadCount.value > 0 && albumDownloadCount.value === albumTrackTotal.value)

watch([() => props.destination, () => props.result], () => {
  if (props.destination?.scope === 'artist') {
    const primary = props.result.artists.find(artist => artist.id === props.destination?.id)
    const parts: string[] = []
    if (primary?.release_count != null) parts.push(t('collectionReleases', { count: primary.release_count }))
    else if (!props.result.partial) parts.push(t('collectionReleases', { count: props.result.albums.length }))
    emit('collectionSubtitle', parts.join(' · '))
  } else if (props.destination?.scope === 'release') {
    const album = props.result.albums.find(album => album.id === props.destination?.id) ?? props.result.tracks[0]?.album
    const artist = album?.artist ?? props.result.tracks[0]?.artist
    const artists: DiscoveryDestination[] = artist ? [{ kind: 'discovery', scope: 'artist', id: artist.id, title: artist.name, artwork: artwork(artist.artwork) }] : []
    const parts = [album?.release_date?.slice(0, 4)]
    if (props.result.next_offset === null && !props.result.partial) {
      const ms = props.result.tracks.reduce((sum, track) => sum + track.duration_ms, 0)
      parts.push(t('playlistItemCount', { count: props.result.tracks.length }), t('collectionDuration', { hours: Math.floor(ms / 3600000), minutes: Math.floor(ms / 60000) % 60 }))
    }
    emit('collectionSubtitle', parts.filter(Boolean).join(' · '), artists)
  }
}, { immediate: true })

function discoveryMenuTarget(track: DiscoveryTrack) {
  const target = trackMenuTarget({ kind: 'discovery', track, artwork: artwork(track.album?.artwork) })
  const known = credits.known(track)
  return known ? { ...target, artists: resolveCreditDestinations(known, props.result.canonical_artists) } : target
}

async function albumAction(action: 'play' | 'shuffle' | 'download') {
  const destination = props.destination
  if (destination?.scope !== 'release' || collectionBusy.value || busy.value || props.audioBusy) return
  const attempt = generation
  collectionBusy.value = true
  try {
    if (action === 'download') {
      const entries = (rows: DiscoveryTrack[]) => rows.filter(track => !downloaded(track))
        .map(track => ({ kind: 'discovery' as const, track }))
      if (props.result.partial) notify.error(t('discoveryPartial'))
      await albumDownloads?.enqueuePages(entries(tracks.value), props.result.next_offset, async (offset, signal) => {
        const page = await collectionReads.read(native => discoverCatalog({ scope: 'release', id: destination.id, offset }, false, native), { signal })
        if (page.partial && generation === attempt) notify.error(t('discoveryPartial'))
        return { entries: page.tracks.map(track => ({ kind: 'discovery' as const, track })), next: page.next_offset }
      }, reason => notify.error(t(isCollectionLimit(reason) ? 'collectionLimitReached' : 'catalogUnavailable')), { id: `discovery-album:${destination.id}`, title: destination.title })
      return
    }
    const list = [...tracks.value]
    const control = new AbortController()
    collectionPlaybackRead = control
    if (props.result.next_offset !== null) {
      await walkPages<number | null>(props.result.next_offset, async (offset, signal) => {
        if (offset === null) return null
        const page = await collectionReads.read(native => discoverCatalog({ scope: 'release', id: destination.id, offset }, false, native), { signal })
        if (page.partial) throw new Error('Incomplete release')
        enforceCollectionSize(list.length + page.tracks.length)
        list.push(...page.tracks)
        return page.next_offset
      }, { signal: control.signal, active: () => attempt === generation, repeatedMessage: 'Repeated discovery offset' })
    }
    if (attempt !== generation) return
    if (list.length) {
      emit('playContext', list.map(playback), 0, action === 'shuffle')
    }
  } catch (reason) {
    if (attempt === generation) notify.error(t(isCollectionLimit(reason) ? 'collectionLimitReached' : 'catalogUnavailable'))
  } finally {
    if (attempt === generation) {
      collectionPlaybackRead = undefined
      collectionBusy.value = false
    }
  }
}

function duration(ms?: number | null) {
  if (!ms) return '—'
  const seconds = Math.floor(ms / 1000)
  return `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, '0')}`
}

function unifiedPlayback(): PlaybackTrack[] {
  const local: PlaybackTrack[] = props.search ? catalogPlaybackTracks(props.localTracks) : []
  return [...local, ...tracks.value.map(playback)]
}

function play(index: number) {
  emit('playContext', unifiedPlayback(), (props.search ? props.localTracks.length : 0) + index)
}

function playLocal(index: number) {
  emit('playContext', unifiedPlayback(), index)
}

async function like(track: DiscoveryTrack) {
  if (busy.value || !props.sourcePlayback || props.likeSaving) return false
  if (likeDisabled(track.id)) return false
  const recording = knownRecording(track.id)
  if (recording && likes?.discoveryLike(track.id)) {
    emit('toggleLike', recording)
    return true
  }
  const attempt = generation
  const owner = likes?.profile()
  const current = () => attempt === generation && owner === likes?.profile()
  busy.value = track.id
  try {
    const local = likes?.discoveryState(track.id)?.kind === 'missing' ? null : await queueDiscoveryLike(track.id)
    if (!current()) return false
    const success = local || await submitDiscoveryAction(track, 'like', current)
    if (!current()) return false
    if (!success) notify.error(t('discoveryNoAudio'))
    else {
      if (local) likes?.changed({ id: local }, { active: true, pending: true, conflict: false })
      likes?.discoveryPublished(track.id)
      emit('saved')
    }
    return Boolean(success)
  } catch (reason) {
    if (current()) notify.error(t(reason === 'OUTBOX_CONFLICT' ? 'likeNeedsReview' : 'likeSaveFailed'))
    return false
  } finally {
    if (current()) {
      busy.value = undefined
    }
  }
}
</script>

<template>
  <section id="catalog-discovery" ref="discoveryRoot" :class="[$style.section, { [$style['artist-mode']]: discography }]" :aria-busy="loading">
    <UiMediaSlider
      v-if="search && (!filter || filter === 'artist') && (localArtists.length || extraArtists.length || artistLabels.length)"
      :title="t('catalogArtists')" size="artist" :previous-label="t('carouselPrevious')" :next-label="t('carouselNext')"
    >
      <CatalogMediaCard v-for="entry in localArtists" :key="entry.artist.id" :entry="entry" :artist-subtitle="artistProvider(entry.artist.discovery_id)" @open="$emit('open', $event)" />
      <UiArtistCard
        v-for="artist in extraArtists" :key="artist.id" :title="artist.name" :artwork="artwork(artist.artwork)" :subtitle="artistSources(artist, result)" :multiline-subtitle="Boolean(result.canonical_artists?.[artist.id])"
        @open="$emit('open', discoveryArtistDestination(artist, result, artwork(artist.artwork)))"
      />
      <UiArtistCard v-for="[id, name] in artistLabels" :key="id" :title="name" :interactive="false" />
    </UiMediaSlider>
    <UiMediaSlider
      v-if="search && (!filter || filter === 'release') && (unifiedAlbums.length)"
      :title="t('catalogReleases')" :previous-label="t('carouselPrevious')" :next-label="t('carouselNext')"
    >
      <template v-for="entry in unifiedAlbums" :key="`${entry.kind}:${entry.id}`">
        <CatalogMediaCard v-if="entry.kind === 'local'" :entry="entry.entry" @open="$emit('open', $event)" />
        <UiAlbumCard
          v-else-if="entry.kind === 'discovery'" :title="entry.album.title" :subtitle="entry.album.artist?.name"
          :artwork="artwork(entry.album.artwork)" @open="$emit('open', { kind: 'discovery', scope: 'release', id: entry.id, title: entry.album.title, artwork: artwork(entry.album.artwork) })"
        />
        <UiAlbumCard v-else :title="entry.album.title" :subtitle="entry.album.artistNames.join(', ')" :disabled="metadataActionBusy" @open="openRelease(entry.id)" />
      </template>
    </UiMediaSlider>
    <Teleport v-if="artistPage && !groupedArtist" :to="artistActionsTarget ?? 'body'" :disabled="!artistActionsTarget">
      <UiCollectionActions
        v-if="artistPage && !groupedArtist" caption :playable="sourcePlayback && (loading || tracks.length > 0)" :busy="audioBusy || loading || Boolean(busy)"
        @play="shuffled => $emit('playContext', tracks.map(track => ({ kind: 'discovery', track, artwork: artwork(track.album?.artwork) })), 0, shuffled)"
      >
        <slot name="artist-actions" />
      </UiCollectionActions>
    </Teleport>
    <UiCollectionActions
      v-if="destination?.scope === 'release'" header-target="collection-header-actions" :playable="sourcePlayback && tracks.length > 0"
      :busy="audioBusy || loading || collectionBusy || Boolean(busy)" @play="shuffled => albumAction(shuffled ? 'shuffle' : 'play')"
    >
      <slot name="album-actions" />
      <slot
        v-if="sourcePlayback && tracks.length" name="album-download"
        :model="{ title: destination.title, complete: albumDownloaded, count: albumDownloadCount, total: albumTrackTotal,
                  active: albumDownloads?.active(`discovery-album:${destination.id}`), downloading: collectionBusy, disabled: audioBusy || loading || Boolean(busy) }"
        :download="() => albumAction('download')" :cancel="() => albumDownloads?.cancelCollection(`discovery-album:${destination?.id}`)"
      />
    </UiCollectionActions>
    <div v-if="discography" :class="$style['discography-header']" data-discography-header>
      <div :inert="searchExpanded" :class="[$style.tabs, { [$style['search-hidden']]: searchExpanded }]" role="tablist" :aria-label="t('artistDiscography')">
        <UiButton id="artist-discography-tab" role="tab" variant="ghost" :aria-selected="artistTab === 'discography'" aria-controls="artist-discography-panel" :tabindex="artistTab === 'discography' ? 0 : -1" @click="artistTab = 'discography'" @keydown.home.prevent="focusArtistTab('discography')" @keydown.end.prevent="focusArtistTab('popular')" @keydown.left.prevent="focusArtistTab('popular')" @keydown.right.prevent="focusArtistTab('popular')">
          {{ t('artistDiscography') }}
        </UiButton>
        <UiButton id="artist-popular-tab" role="tab" variant="ghost" :aria-selected="artistTab === 'popular'" aria-controls="artist-popular-panel" :tabindex="artistTab === 'popular' ? 0 : -1" @click="artistTab = 'popular'" @keydown.home.prevent="focusArtistTab('discography')" @keydown.end.prevent="focusArtistTab('popular')" @keydown.left.prevent="focusArtistTab('discography')" @keydown.right.prevent="focusArtistTab('discography')">
          {{ t('artistPopularTracks') }}
        </UiButton>
      </div>
      <div v-show="artistTab === 'discography' && !releaseActions?.editMode" ref="toolbarTarget" :class="$style['toolbar-target']" />
    </div>
    <div v-show="!discography || artistTab === 'popular'" :id="discography ? 'artist-popular-panel' : undefined" :class="!discography ? $style.regular : $style.popular" :role="discography ? 'tabpanel' : undefined" :aria-labelledby="discography ? 'artist-popular-tab' : undefined">
      <slot name="artist-popular" />
      <template v-if="popularLoading">
        <h2>{{ t('artistPopularTracks') }}</h2>
        <UiTrackListSkeleton hide-header />
        <UiButton :class="$style.toggle" variant="ghost" disabled aria-hidden="true">
          <UiSkeleton :class="$style['toggle-line']" />
        </UiButton>
      </template>
      <template v-else-if="tracks.length || metadataTracks.length || (search && (localTracks.length))">
        <h2>{{ t(artistPage ? 'artistPopularTracks' : 'catalogRecordings') }}</h2>
        <UiTrackList :hide-header="artistPage" :hide-album="destination?.scope === 'release'">
          <slot name="local-tracks" :play="playLocal" />
          <li v-for="(track, index) in visibleTracks" :key="`${track.id}:${index}`">
            <UiTrackRow
              :data-discovery-track="track.id" :position="index + 1 + (search ? localTracks.length : 0)" :active="activeTrackKey === playbackTrackKey(playback(track))" :playing="playing"
              :resolving="audioResolving && activeTrackKey === playbackTrackKey(playback(track))"
              :title="track.title" :subtitle="credits.label(track, result.canonical_artists)" :album="track.album?.title"
              :artwork="artwork(track.album?.artwork)" :duration="duration(track.duration_ms)"
              :disabled="audioBusy || Boolean(busy)" :play-label="sourcePlayback ? t('trackPlay', { title: track.title }) : undefined"
              @play="play(index)"
            >
              <template #actions>
                <slot
                  name="track-download" :title="track.title"
                  :state="sourcePlayback ? { ...discoveryDownloadState(downloaded(track), pending(track), Boolean(audioBusy || downloadBusy)), readOnly: !directDownload(track) && Boolean(peerDownload(track)) } : undefined"
                  :download="() => download(track)"
                />
                <UiIconButton v-if="sourcePlayback" compact data-track-row-action="like" :label="t('trackLike', { title: track.title })" :pressed="isLiked(track.id)" :busy="likes?.discoveryLookupPending(track.id)" :disabled="Boolean(busy) || audioBusy || likeSaving || likeDisabled(track.id)" @click="like(track)">
                  <Heart :size="18" aria-hidden="true" :fill="isLiked(track.id) ? 'currentColor' : 'none'" />
                </UiIconButton>
              </template>
              <template #menu>
                <TrackMenuButton :target="discoveryMenuTarget(track)" />
              </template>
            </UiTrackRow>
          </li>
          <li v-for="(track, index) in metadataTracks" :key="`metadata:${track.id}`">
            <UiTrackRow
              :title="track.title" :subtitle="track['artist-credit'].map(credit => credit.name).join(', ')"
              :position="localTracks.length + visibleTracks.length + index + 1" :album="track.releases.find(release => !release.status || release.status === 'Official')?.title"
              :duration="duration(track.length)" :play-label="sourcePlayback ? t('trackPlay', { title: track.title }) : undefined"
              :disabled="audioBusy || metadataActionBusy" @play="playMetadata(track)"
            >
              <template #actions>
                <UiButton variant="ghost" :disabled="metadataActionBusy" @click="openRecordingRelease(track)">
                  {{ t('catalogRelease') }}
                </UiButton>
              </template>
            </UiTrackRow>
          </li>
        </UiTrackList>
        <UiButton
          v-if="artistPage && tracks.length > popularCount" id="artist-popular-toggle" :class="$style.toggle"
          variant="ghost" :aria-expanded="expanded" @click="expanded = !expanded"
        >
          {{ t(expanded ? 'artistShowLess' : 'artistShowAll') }}
        </UiButton>
      </template>
      <p v-if="discography && !popularLoading && !tracks.length && !$slots['artist-popular']" role="status">
        {{ t('artistPopularEmpty') }}
      </p>
    </div>
    <ArtistDiscography
      v-if="discography && visibility" v-show="artistTab === 'discography'" id="artist-discography-panel" ref="releaseActions" v-model:search-expanded="searchExpanded" role="tabpanel" aria-labelledby="artist-discography-tab" :entries="unifiedAlbums" :result="result" :artist-id="mergeArtistId" :artist-key="artistKey" :more="artistMore" :visibility-scope="visibilityScope" :visibility="visibility" :downloaded-count="artistDownloadedCount"
      :toolbar-target="toolbarTarget" :toolbar-visible="artistTab === 'discography'"
      :guest-root="result.artists[0]?.id" :loading="loading || Boolean(releasesLoading)"
      :metadata-busy="Boolean(metadataActionBusy)" :artwork="artwork" :playable="sourcePlayback && !audioBusy && !busy" :download-items="downloadItems"
      @open="$emit('open', $event)" @open-metadata="openRelease" @play="$emit('playContext', $event, 0)" @merged="$emit('releasesMerged')" @downloaded="$emit('artistDownloaded')" @more="$emit('more')"
    />
    <UiButton v-if="!search && !discography && !hideTracks && (!filter || filter === 'recording') && result.next_offset !== null" id="discovery-more" variant="ghost" :disabled="loading" @click="$emit('more')">
      {{ t('catalogMore') }}
    </UiButton>
    <CatalogSearchSkeleton v-if="search && metadataLoading && !metadataItems?.length && !result.artists.length && !result.albums.length && !result.tracks.length && !localEntries?.length" :filter="filter" />
  </section>
</template>

<style module lang="scss" src="./DiscoveryResults.module.scss" />
