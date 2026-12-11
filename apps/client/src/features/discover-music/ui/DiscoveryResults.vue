<script setup lang="ts">
import type { PlaybackTrack } from '../../../entities/playback-queue'
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { CatalogFilter, CatalogTrack, DiscoveryAlbum, DiscoveryDestination, DiscoveryResult, DiscoveryTrack, DownloadItem } from '../../../shared/platform'
import type { QueuedDownload } from '../../../shared/platform/downloads'
import { Heart } from '@lucide/vue'
import { computed, onScopeDispose, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { TrackMenuButton, trackMenuTarget, useVisibleDiscoveryCredits } from '../../../entities/playback-queue'
import { discoverCatalog, requestExternalAction } from '../../../shared/platform'
import { isPendingDownload } from '../../../shared/platform/downloads'
import { notify, UiAlbumCard, UiArtistCard, UiButton, UiCollectionActions, UiIconButton, UiMediaGrid, UiMediaSlider, UiTrackList, UiTrackRow } from '../../../shared/ui'
import { TrackDownloadButton } from '../../manage-downloads'
import { matchesLocalRecording } from '../model/recordingIdentity'
import { resolveDiscoveryTrack } from '../model/resolveDiscoveryTrack'
import { queueSourceCheck } from '../model/searchQueue'
import { useDiscoveryArtwork } from '../model/useDiscoveryArtwork'
import { useDiscoveryPrefetch } from '../model/useDiscoveryPrefetch'

const props = defineProps<{
  result: DiscoveryResult
  filter?: CatalogFilter
  destination?: DiscoveryDestination
  revision: number
  localTracks: CatalogTrack[]
  audioBusy: boolean
  sourcePlayback: boolean
  loading: boolean
  hideTracks?: boolean
  activeTrackKey?: string
  playing?: boolean
  downloadItems?: DownloadItem[]
  queuedDownloads?: QueuedDownload[]
  downloadBusy?: boolean
}>()
const emit = defineEmits<{ open: [destination: DiscoveryDestination]; more: []; saved: []; removeDownload: [item: DownloadItem]; playContext: [tracks: PlaybackTrack[], index: number, shuffled?: boolean]; collectionSubtitle: [subtitle: string] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const { artwork } = useDiscoveryArtwork(() => props.result)
const busy = ref<string>()
const discoveryRoot = ref<HTMLElement>()
const submitted = ref<Set<string>>(new Set())
const liked = ref<Set<string>>(new Set())
const resolvingDownload = ref<string>()
const collectionBusy = ref(false)
const albumDownloads = new Map<string, DiscoveryTrack>()
let generation = 0

watch([() => props.revision, () => props.destination?.id], () => {
  generation++
  collectionBusy.value = false
  albumDownloads.clear()
  busy.value = undefined
  resolvingDownload.value = undefined
  submitted.value = new Set()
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

useDiscoveryPrefetch(
  () => discoveryRoot.value,
  () => visibleTracks.value,
  () => props.sourcePlayback && !props.audioBusy && !busy.value && !props.loading && !props.hideTracks,
  () => `${props.revision}:${props.destination?.scope ?? ''}:${props.destination?.id ?? ''}`,
)

function downloaded(track: DiscoveryTrack) {
  return props.downloadItems?.find(item => item.identity_keys?.includes(`discovery:${track.id}`)
    || props.localTracks.some(local => local.id === item.recording_id && matchesLocalRecording(track, local)))
}

function pending(track: DiscoveryTrack) {
  return resolvingDownload.value === track.id || submitted.value.has(track.id)
    || props.queuedDownloads?.some(item => isPendingDownload(item) && item.discovery_id === track.id)
}

watch(() => props.queuedDownloads, (queue) => {
  if (queue) submitted.value = new Set()
})

function download(track: DiscoveryTrack) {
  const item = downloaded(track)
  if (item) emit('removeDownload', item)
  else if (!pending(track)) void act(track, 'download')
}

const albumDownloaded = computed(() => !props.result.partial && props.result.next_offset === null && tracks.value.length > 0 && tracks.value.every(track => downloaded(track)))

const sourceErrors = new Set([
  'EXTERNAL_SOURCE_MISSING', 'EXTERNAL_PROVIDER_UNAVAILABLE', 'EXTERNAL_AUDIO_UNAVAILABLE',
  'DOWNLOAD_IDENTITY_MISMATCH', 'AUDIO_FORMAT_UNSUPPORTED',
])

function failedSources(track: DiscoveryTrack) {
  return (props.queuedDownloads ?? []).filter(item => item.discovery_id === track.id
    && item.recording_id && item.source_key && item.error && sourceErrors.has(item.error))
}

// Keep the first pass moving through the album. Once it is queued, replace
// failed transfers with another verified source while this release is open.
watch([() => props.queuedDownloads, collectionBusy, busy], () => {
  if (collectionBusy.value || busy.value || !props.sourcePlayback) return
  for (const [id, track] of albumDownloads) {
    if (downloaded(track)) {
      albumDownloads.delete(id)
      continue
    }
    if (pending(track) || !failedSources(track).length) continue
    albumDownloads.delete(id)
    void act(track, 'download')
    return
  }
})

watch([() => props.destination, () => props.result], () => {
  if (props.destination?.scope === 'artist') {
    const primary = props.result.artists.find(artist => artist.id === props.destination?.id)
    const parts: string[] = []
    if (primary?.release_count != null) parts.push(t('collectionReleases', { count: primary.release_count }))
    else if (!props.result.partial) parts.push(t('collectionReleases', { count: props.result.albums.length }))
    emit('collectionSubtitle', parts.join(' · '))
  } else if (props.destination?.scope === 'release') {
    const album = props.result.albums.find(album => album.id === props.destination?.id) ?? props.result.tracks[0]?.album
    const parts = [album?.artist?.name ?? props.result.tracks[0]?.artist.name, album?.release_date?.slice(0, 4)]
    if (props.result.next_offset === null && !props.result.partial) {
      const ms = props.result.tracks.reduce((sum, track) => sum + track.duration_ms, 0)
      parts.push(t('playlistItemCount', { count: props.result.tracks.length }), t('collectionDuration', { hours: Math.floor(ms / 3600000), minutes: Math.floor(ms / 60000) % 60 }))
    }
    emit('collectionSubtitle', parts.filter(Boolean).join(' · '))
  }
}, { immediate: true })

async function albumAction(action: 'play' | 'shuffle' | 'download') {
  const destination = props.destination
  if (destination?.scope !== 'release' || collectionBusy.value || busy.value || props.audioBusy) return
  const attempt = generation
  collectionBusy.value = true
  try {
    const list = [...tracks.value]
    const seen = new Set<number>()
    let next = props.result.next_offset
    let partial = props.result.partial
    while (next !== null) {
      if (seen.has(next)) throw new Error('Repeated discovery offset')
      seen.add(next)
      const page = await discoverCatalog({ scope: 'release', id: destination.id, offset: next })
      if (attempt !== generation) return
      list.push(...page.tracks)
      partial ||= page.partial
      next = page.next_offset
    }
    if (action === 'download') {
      if (partial) notify.error(t('discoveryPartial'))
      for (const track of new Map(list.map(track => [track.id, track])).values()) {
        if (attempt !== generation) return
        if (downloaded(track) || pending(track)) continue
        if (await act(track, 'download') && attempt === generation) albumDownloads.set(track.id, track)
      }
    } else if (list.length) {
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

async function act(track: DiscoveryTrack, action: 'like' | 'download') {
  if (busy.value || !props.sourcePlayback) return false
  const attempt = generation
  const current = () => attempt === generation
  const failed = action === 'download' ? failedSources(track) : []
  busy.value = track.id
  if (action === 'download') resolvingDownload.value = track.id
  try {
    const success = await resolveDiscoveryTrack(track, async candidate => {
      if (!current() || failed.some(item => item.source_key === `external:${candidate.provider}:${candidate.external_id}`)) return false
      if (await queueSourceCheck(candidate, current) !== true || !current()) return false
      await requestExternalAction(candidate, action, {
        title: track.title,
        artist: track.artist.name,
        discovery_id: track.id,
        artist_id: track.artist.id,
        album_id: track.album?.id ?? null,
        album: track.album?.title ?? null,
        artwork_url: track.album?.artwork ?? null,
        artist_artwork_url: track.artist.artwork ?? null,
      })
      return true
    }, current)
    if (!current()) return false
    if (!success) notify.error(t('discoveryNoAudio'))
    else {
      if (action === 'download') submitted.value.add(track.id)
      if (action === 'like') liked.value.add(track.id)
      emit('saved')
    }
    return success
  } finally {
    if (current()) {
      busy.value = undefined
      resolvingDownload.value = undefined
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
      <TrackDownloadButton
        v-if="sourcePlayback && tracks.length" :title="destination.title" :downloaded="albumDownloaded"
        :downloading="collectionBusy || tracks.some(track => pending(track))" :disabled="albumDownloaded || audioBusy || loading || Boolean(busy)"
        @download="albumAction('download')"
      />
    </UiCollectionActions>
    <template v-if="tracks.length">
      <h2>{{ t(artistPage ? 'artistPopularTracks' : 'catalogRecordings') }}</h2>
      <UiTrackList :hide-header="artistPage">
        <li v-for="(track, index) in visibleTracks" :key="`${track.id}:${index}`">
          <UiTrackRow
            :data-discovery-track="track.id" :position="index + 1" :active="activeTrackKey === `discovery:${track.id}`" :playing="playing"
            :title="track.title" :subtitle="credits.label(track)" :album="track.album?.title"
            :artwork="artwork(track.album?.artwork)" :duration="duration(track.duration_ms)"
            :disabled="audioBusy || Boolean(busy)" :play-label="sourcePlayback ? t('trackPlay', { title: track.title }) : undefined"
            @play="play(index)"
          >
            <template #actions>
              <UiIconButton v-if="sourcePlayback" compact :label="t('trackLike', { title: track.title })" :pressed="liked.has(track.id)" :disabled="Boolean(busy) || audioBusy || liked.has(track.id)" @click="act(track, 'like')">
                <Heart :size="18" aria-hidden="true" />
              </UiIconButton>
              <TrackDownloadButton
                v-if="sourcePlayback" compact :title="track.title" :downloaded="Boolean(downloaded(track))" :downloading="pending(track)"
                :disabled="Boolean(busy) || audioBusy || downloadBusy" @download="download(track)"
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
