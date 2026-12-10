<script setup lang="ts">
import type { PlaybackTrack } from '../../../entities/playback-queue'
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { CatalogFilter, CatalogTrack, DiscoveryDestination, DiscoveryResult, DiscoveryTrack } from '../../../shared/platform'
import { Download, Heart, LoaderCircle } from '@lucide/vue'
import { computed, onScopeDispose, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { requestExternalAction } from '../../../shared/platform'
import { UiAlbumCard, UiArtistCard, UiButton, UiIconButton, UiMediaSlider, UiTrackList, UiTrackRow } from '../../../shared/ui'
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
}>()
const emit = defineEmits<{ open: [destination: DiscoveryDestination]; more: []; saved: []; playContext: [tracks: PlaybackTrack[], index: number] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const { artwork } = useDiscoveryArtwork(() => props.result)
const busy = ref<string>()
const discoveryRoot = ref<HTMLElement>()
const states = ref<Record<string, 'queued' | 'error'>>({})
const liked = ref<Set<string>>(new Set())
const resolvingDownload = ref<string>()
let generation = 0

watch([() => props.revision, () => props.destination?.id], () => {
  generation++
  busy.value = undefined
  resolvingDownload.value = undefined
  states.value = {}
  liked.value = new Set()
})
onScopeDispose(() => { generation++ })

const tracks = computed(() => {
  if (props.hideTracks || (props.filter && props.filter !== 'recording')) return []
  if (props.destination?.scope === 'release') return props.result.tracks
  return props.result.tracks.filter(track => !props.localTracks.some(local => matchesLocalRecording(track, local)))
})

useDiscoveryPrefetch(
  () => discoveryRoot.value,
  () => tracks.value,
  () => props.sourcePlayback && !props.audioBusy && !busy.value && !props.loading && !props.hideTracks,
  () => `${props.revision}:${props.destination?.scope ?? ''}:${props.destination?.id ?? ''}`,
)

function duration(ms: number) {
  const seconds = Math.floor(ms / 1000)
  return `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, '0')}`
}

function play(index: number) {
  const list: PlaybackTrack[] = tracks.value.map(track => ({ kind: 'discovery', track, artwork: artwork(track.album?.artwork) }))
  emit('playContext', list, index)
}

async function act(track: DiscoveryTrack, action: 'like' | 'download') {
  if (busy.value || props.audioBusy || !props.sourcePlayback) return
  const attempt = generation
  const current = () => attempt === generation
  busy.value = track.id
  if (action === 'download') resolvingDownload.value = track.id
  delete states.value[track.id]
  try {
    const success = await resolveDiscoveryTrack(track, async candidate => {
      if (!current()) return false
      if (await queueSourceCheck(candidate, current) !== true || !current()) return false
      const cover = artwork(track.album?.artwork)
      await requestExternalAction(candidate, action, {
        title: track.title,
        artist: track.artist.name,
        album: track.album?.title ?? null,
        artwork_url: track.album?.artwork ?? null,
        cover_data: cover?.startsWith('data:image/') ? cover : null,
      })
      return true
    }, current)
    if (!current()) return
    if (!success) states.value[track.id] = 'error'
    else {
      states.value[track.id] = 'queued'
      if (action === 'like') liked.value.add(track.id)
      emit('saved')
    }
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
      v-if="destination?.scope !== 'release' && (!filter || filter === 'release') && result.albums.length"
      :title="t('catalogReleases')" :previous-label="t('carouselPrevious')" :next-label="t('carouselNext')"
    >
      <UiAlbumCard
        v-for="album in result.albums" :key="album.id" :title="album.title" :subtitle="album.artist?.name"
        :artwork="artwork(album.artwork)"
        @open="$emit('open', { kind: 'discovery', scope: 'release', id: album.id, title: album.title, artwork: artwork(album.artwork) })"
      />
    </UiMediaSlider>
    <template v-if="tracks.length">
      <h2>{{ t('catalogRecordings') }}</h2>
      <UiTrackList>
        <li v-for="(track, index) in tracks" :key="`${track.id}:${index}`">
          <UiTrackRow
            :data-discovery-track="track.id" :position="index + 1" :active="activeTrackKey === `discovery:${track.id}`" :playing="playing"
            :title="track.title" :subtitle="track.artist.name" :album="track.album?.title"
            :artwork="artwork(track.album?.artwork)" :duration="duration(track.duration_ms)"
            :disabled="audioBusy || Boolean(busy)" :play-label="sourcePlayback ? t('trackPlay', { title: track.title }) : undefined"
            @play="play(index)"
          >
            <template v-if="sourcePlayback" #actions>
              <UiIconButton compact :label="t('trackLike', { title: track.title })" :pressed="liked.has(track.id)" :disabled="Boolean(busy) || audioBusy || liked.has(track.id)" @click="act(track, 'like')">
                <Heart :size="18" aria-hidden="true" />
              </UiIconButton>
              <UiIconButton compact :label="t('trackDownload', { title: track.title })" :disabled="Boolean(busy) || audioBusy" @click="act(track, 'download')">
                <LoaderCircle v-if="resolvingDownload === track.id" :size="18" aria-hidden="true" :class="$style.spinner" />
                <Download v-else :size="18" aria-hidden="true" />
              </UiIconButton>
            </template>
            <template v-if="busy === track.id || states[track.id]" #feedback>
              <span v-if="busy === track.id" role="status">{{ t('discoveryResolvingAudio') }}</span>
              <span v-else-if="states[track.id] === 'queued'" role="status">{{ t('externalActionQueued') }}</span>
              <span v-else role="alert">{{ t('discoveryNoAudio') }}</span>
            </template>
          </UiTrackRow>
        </li>
      </UiTrackList>
    </template>
    <UiButton v-if="!hideTracks && (!filter || filter === 'recording') && result.next_offset !== null" id="discovery-more" variant="ghost" :disabled="loading" @click="$emit('more')">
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

.spinner {
  animation: spin 1s linear infinite;
}

@keyframes spin {
  to {
    transform: rotate(360deg);
  }
}

@media (prefers-reduced-motion: reduce) {
  .spinner {
    animation: none;
  }
}
</style>
