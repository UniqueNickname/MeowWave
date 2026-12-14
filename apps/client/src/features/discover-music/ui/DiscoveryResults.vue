<script setup lang="ts">
import type { PlaybackTrack } from '../../../entities/playback-queue'
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { CatalogFilter, CatalogTrack, DiscoveryAlbum, DiscoveryDestination, DiscoveryResult, DiscoveryTrack, DownloadItem } from '../../../shared/platform'
import type { QueuedDownload } from '../../../shared/platform/downloads'
import { Heart } from '@lucide/vue'
import { computed, onScopeDispose, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { TrackMenuButton, trackMenuTarget, useVisibleDiscoveryCredits } from '../../../entities/playback-queue'
import { discoverCatalog } from '../../../shared/platform'
import { isPendingDownload } from '../../../shared/platform/downloads'
import { notify, UiAlbumCard, UiArtistCard, UiButton, UiCollectionActions, UiIconButton, UiMediaGrid, UiMediaSlider, UiTrackList, UiTrackRow } from '../../../shared/ui'
import { CollectionDownloadButton, TrackDownloadButton } from '../../manage-downloads'
import { useAlbumDownloadQueue } from '../model/albumDownloadQueue'
import { matchesLocalRecording } from '../model/recordingIdentity'
import { submitDiscoveryAction } from '../model/submitDiscoveryAction'
import { useDiscoveryArtwork } from '../model/useDiscoveryArtwork'

const props = defineProps<{
  result: DiscoveryResult
  filter?: CatalogFilter
  destination?: DiscoveryDestination
  revision: number
  localTracks: CatalogTrack[]
  audioBusy: boolean
  audioResolving?: boolean
  sourcePlayback: boolean
  loading: boolean
  hideTracks?: boolean
  activeTrackKey?: string
  playing?: boolean
  downloadItems?: DownloadItem[]
  queuedDownloads?: QueuedDownload[]
  downloadBusy?: boolean
}>()
const emit = defineEmits<{ open: [destination: DiscoveryDestination]; more: []; saved: []; removeDownload: [item: DownloadItem]; playContext: [tracks: PlaybackTrack[], index: number, shuffled?: boolean]; collectionSubtitle: [subtitle: string, artists?: DiscoveryDestination[]]; collectionArtwork: [destination: DiscoveryDestination, artwork: string] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const { artwork } = useDiscoveryArtwork(() => props.result)
const headerArtwork = computed(() => {
  const destination = props.destination
  if (!destination) return undefined
  if (destination.scope === 'artist') {
    return artwork(props.result.artists.find(artist => artist.id === destination.id)?.artwork)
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
const liked = ref<Set<string>>(new Set())
const collectionBusy = ref(false)
const albumDownloads = useAlbumDownloadQueue()
let generation = 0

watch([() => props.revision, () => props.destination?.id], () => {
  generation++
  collectionBusy.value = false
  busy.value = undefined
  liked.value = new Set()
})
onScopeDispose(() => { generation++ })

const artistPage = computed(() => props.destination?.scope === 'artist')
const expanded = ref(false)
watch([() => props.destination?.id, () => props.destination?.scope, () => props.revision], () => { expanded.value = false })
const tracks = computed(() => {
  if (props.hideTracks || (props.filter && props.filter !== 'recording')) return []
  if (props.destination?.scope === 'release') return props.result.tracks
  if (artistPage.value) return props.result.tracks.slice(0, 10)
  return props.result.tracks.filter(track => !props.localTracks.some(local => matchesLocalRecording(track, local)))
})

const visibleTracks = computed(() => artistPage.value && !expanded.value ? tracks.value.slice(0, 5) : tracks.value)
const credits = useVisibleDiscoveryCredits(() => discoveryRoot.value, () => visibleTracks.value)
const releaseGroups = computed(() => {
  const sorted = [...new Map(props.result.albums.map(album => [album.id, album])).values()]
    .sort((a, b) => (b.release_date ?? '').localeCompare(a.release_date ?? ''))
  return [
    { label: 'artistSingles' as const, items: sorted.filter(album => album.release_type === 'single' || album.release_type === 'ep') },
    { label: 'artistAlbums' as const, items: sorted.filter(album => album.release_type === 'album') },
    { label: 'artistOtherReleases' as const, items: sorted.filter(album => !['album', 'single', 'ep'].includes(album.release_type ?? '')) },
  ]
})

function releaseSubtitle(album: DiscoveryAlbum) {
  const kind = album.release_type === 'single' ? 'releaseSingle' : album.release_type === 'ep' ? 'releaseEp' : album.release_type === 'album' ? 'trackListAlbum' : 'catalogRelease'
  return [album.release_date?.slice(0, 4), t(kind)].filter(Boolean).join(' · ')
}


function downloaded(track: DiscoveryTrack) {
  return props.downloadItems?.find(item => item.discovery_track_id === track.id || item.identity_keys?.includes(`discovery:${track.id}`)
    || props.localTracks.some(local => local.id === item.recording_id && matchesLocalRecording(track, local)))
}

function pending(track: DiscoveryTrack) {
  return albumDownloads?.pending({ kind: 'discovery', track })
    || props.queuedDownloads?.some(item => isPendingDownload(item) && item.discovery_id === track.id)
}

function download(track: DiscoveryTrack) {
  const item = downloaded(track)
  if (item) emit('removeDownload', item)
  else if (!pending(track)) albumDownloads?.enqueueTrack({ kind: 'discovery', track })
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
      await albumDownloads?.enqueuePages(entries(tracks.value), props.result.next_offset, async (offset) => {
        const page = await discoverCatalog({ scope: 'release', id: destination.id, offset })
        if (page.partial && generation === attempt) notify.error(t('discoveryPartial'))
        return { entries: page.tracks.map(track => ({ kind: 'discovery' as const, track })), next: page.next_offset }
      }, () => notify.error(t('catalogUnavailable')), { id: `discovery-album:${destination.id}`, title: destination.title })
      return
    }
    const list = [...tracks.value]
    const seen = new Set<number>()
    let next = props.result.next_offset
    while (next !== null) {
      if (seen.has(next)) throw new Error('Repeated discovery offset')
      seen.add(next)
      const page = await discoverCatalog({ scope: 'release', id: destination.id, offset: next })
      if (attempt !== generation) return
      list.push(...page.tracks)
      next = page.next_offset
    }
    if (list.length) {
      emit('playContext', list.map(track => ({ kind: 'discovery', track, artwork: artwork(track.album?.artwork) })), 0, action === 'shuffle')
    }
  } catch {
    if (attempt === generation) notify.error(t('catalogUnavailable'))
  } finally {
    if (attempt === generation) collectionBusy.value = false
  }
}

function duration(ms: number) {
  const seconds = Math.floor(ms / 1000)
  return `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, '0')}`
}

function play(index: number) {
  const list: PlaybackTrack[] = tracks.value.map(track => ({ kind: 'discovery', track, artwork: artwork(track.album?.artwork) }))
  emit('playContext', list, index)
}

async function like(track: DiscoveryTrack) {
  if (busy.value || !props.sourcePlayback) return false
  const attempt = generation
  const current = () => attempt === generation
  busy.value = track.id
  try {
    const success = await submitDiscoveryAction(track, 'like', current)
    if (!current()) return false
    if (!success) notify.error(t('discoveryNoAudio'))
    else {
      liked.value.add(track.id)
      emit('saved')
    }
    return Boolean(success)
  } finally {
    if (current()) {
      busy.value = undefined
    }
  }
}
</script>

<template>
  <section id="catalog-discovery" ref="discoveryRoot" :class="$style.section" :aria-busy="loading">
    <UiMediaSlider
      v-if="!destination && (!filter || filter === 'artist') && result.artists.length"
      :title="t('catalogArtists')" size="artist" :previous-label="t('carouselPrevious')" :next-label="t('carouselNext')"
    >
      <UiArtistCard
        v-for="artist in result.artists" :key="artist.id" :title="artist.name" :artwork="artwork(artist.artwork)"
        @open="$emit('open', { kind: 'discovery', scope: 'artist', id: artist.id, title: artist.name, artwork: artwork(artist.artwork) })"
      />
    </UiMediaSlider>
    <UiMediaSlider
      v-if="!destination && (!filter || filter === 'release') && result.albums.length"
      :title="t('catalogReleases')" :previous-label="t('carouselPrevious')" :next-label="t('carouselNext')"
    >
      <UiAlbumCard
        v-for="album in result.albums" :key="album.id" :title="album.title" :subtitle="album.artist?.name"
        :artwork="artwork(album.artwork)"
        @open="$emit('open', { kind: 'discovery', scope: 'release', id: album.id, title: album.title, artwork: artwork(album.artwork) })"
      />
    </UiMediaSlider>
    <UiCollectionActions
      v-if="artistPage" :playable="sourcePlayback && tracks.length > 0" :busy="audioBusy || loading || Boolean(busy)"
      @play="shuffled => $emit('playContext', tracks.map(track => ({ kind: 'discovery', track, artwork: artwork(track.album?.artwork) })), 0, shuffled)"
    >
      <slot name="artist-actions" />
    </UiCollectionActions>
    <UiCollectionActions
      v-if="destination?.scope === 'release'" :playable="sourcePlayback && tracks.length > 0"
      :busy="audioBusy || loading || collectionBusy || Boolean(busy)" @play="shuffled => albumAction(shuffled ? 'shuffle' : 'play')"
    >
      <slot name="album-actions" />
      <CollectionDownloadButton
        v-if="sourcePlayback && tracks.length" :title="destination.title" :complete="albumDownloaded" :count="albumDownloadCount" :total="albumTrackTotal"
        :active="albumDownloads?.active(`discovery-album:${destination.id}`)"
        :downloading="collectionBusy" :disabled="audioBusy || loading || Boolean(busy)"
        @download="albumAction('download')" @cancel="albumDownloads?.cancelCollection(`discovery-album:${destination.id}`)"
      />
    </UiCollectionActions>
    <template v-if="tracks.length">
      <h2>{{ t(artistPage ? 'artistPopularTracks' : 'catalogRecordings') }}</h2>
      <UiTrackList :hide-header="artistPage">
        <li v-for="(track, index) in visibleTracks" :key="`${track.id}:${index}`">
          <UiTrackRow
            :data-discovery-track="track.id" :position="index + 1" :active="activeTrackKey === `discovery:${track.id}`" :playing="playing"
            :resolving="audioResolving && activeTrackKey === `discovery:${track.id}`"
            :title="track.title" :subtitle="credits.label(track)" :album="track.album?.title"
            :artwork="artwork(track.album?.artwork)" :duration="duration(track.duration_ms)"
            :disabled="audioBusy || Boolean(busy)" :play-label="sourcePlayback ? t('trackPlay', { title: track.title }) : undefined"
            @play="play(index)"
          >
            <template #actions>
              <UiIconButton v-if="sourcePlayback" compact :label="t('trackLike', { title: track.title })" :pressed="liked.has(track.id)" :disabled="Boolean(busy) || audioBusy || liked.has(track.id)" @click="like(track)">
                <Heart :size="18" aria-hidden="true" />
              </UiIconButton>
              <TrackDownloadButton
                v-if="sourcePlayback" compact :title="track.title" :downloaded="Boolean(downloaded(track))" :downloading="pending(track)"
                :disabled="Boolean(downloaded(track)) && (audioBusy || downloadBusy)" @download="download(track)"
              />
              <TrackMenuButton :target="trackMenuTarget({ kind: 'discovery', track, artwork: artwork(track.album?.artwork) })" />
            </template>
          </UiTrackRow>
        </li>
      </UiTrackList>
      <UiButton
        v-if="artistPage && tracks.length > 5" id="artist-popular-toggle" :class="$style.toggle"
        variant="ghost" :aria-expanded="expanded" @click="expanded = !expanded"
      >
        {{ t(expanded ? 'artistShowLess' : 'artistShowAll') }}
      </UiButton>
    </template>
    <template v-if="artistPage">
      <template v-for="group in releaseGroups" :key="group.label">
        <UiMediaGrid v-if="group.items.length" :title="t(group.label)" :count="group.items.length">
          <UiAlbumCard
            v-for="album in group.items" :key="album.id" :title="album.title" :subtitle="releaseSubtitle(album)"
            :artwork="artwork(album.artwork)"
            @open="$emit('open', { kind: 'discovery', scope: 'release', id: album.id, title: album.title, artwork: artwork(album.artwork) })"
          />
        </UiMediaGrid>
      </template>
    </template>
    <UiButton v-if="!artistPage && !hideTracks && (!filter || filter === 'recording') && result.next_offset !== null" id="discovery-more" variant="ghost" :disabled="loading" @click="$emit('more')">
      {{ t('catalogMore') }}
    </UiButton>
    <p v-if="result.partial" role="status">
      {{ t('discoveryPartial') }}
    </p>
  </section>
</template>

<style module lang="scss">
.section {
  display: grid;
  gap: var(--space-sm);
  margin-block: var(--space-md);
  min-inline-size: 0;
}

.toggle {
  justify-self: start;
}
</style>
