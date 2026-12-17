<script setup lang="ts">
import type { PlaybackTrack, TrackMenuTarget } from '../../../entities/playback-queue'
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { CatalogDestination, CatalogTrack, DiscoveryDestination } from '../../../shared/platform'
import { Heart } from '@lucide/vue'
import { useI18n } from 'vue-i18n'
import { CatalogRow } from '../../../entities/catalog-entry'
import { catalogPlaybackTracks, trackMenuTarget } from '../../../entities/playback-queue'
import { UiIconButton, UiTrackList } from '../../../shared/ui'

const props = defineProps<{
  tracks: CatalogTrack[]
  offline: boolean
  downloaded: ReadonlySet<string>
  pending?: ReadonlySet<string>
  enabled: boolean
  busy: boolean
  activeRecording?: string
  playing?: boolean
  likeState: (track: CatalogTrack) => CatalogTrack['like']
}>()
const emit = defineEmits<{
  play: [tracks: PlaybackTrack[], index: number]
  like: [track: CatalogTrack]
  open: [destination: CatalogDestination | DiscoveryDestination]
}>()
defineSlots<{
  'track-actions': (props: { track: CatalogTrack; target: TrackMenuTarget; state?: { downloaded: boolean; pending?: boolean; disabled: boolean } }) => unknown
}>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })

function play(id: string) {
  const tracks = catalogPlaybackTracks(
    props.tracks.filter(track => !props.offline || props.downloaded.has(track.id)),
    { searchUnregistered: true },
  )
  const index = tracks.findIndex(track => track.kind === 'catalog' && track.recording.id === id)
  if (index >= 0) emit('play', tracks, index)
}
</script>

<template>
  <UiTrackList ordered>
    <li v-for="(track, index) in tracks" :key="track.id">
      <CatalogRow
        :entry="{ kind: 'recording', recording: track }" :position="index + 1" navigable
        :play-label="enabled ? t('trackPlay', { title: track.title }) : undefined"
        :active="track.id === activeRecording" :playing="playing"
        :disabled="busy || (offline && !downloaded.has(track.id))" @play="play(track.id)"
        @open-artist="$emit('open', $event)"
      >
        <template #actions>
          <UiIconButton
            :label="t('recommendationTrackLike', { title: track.title })"
            :pressed="Boolean(likeState(track)?.active)" :disabled="!likeState(track) || likeState(track)?.conflict" @click="$emit('like', track)"
          >
            <Heart :size="18" aria-hidden="true" :fill="likeState(track)?.active ? 'currentColor' : 'none'" />
          </UiIconButton>
          <slot
            name="track-actions" :track="track" :target="trackMenuTarget({ kind: 'catalog', recording: track, searchUnregistered: true })"
            :state="enabled ? { downloaded: downloaded.has(track.id), pending: pending?.has(track.id), disabled: offline && !downloaded.has(track.id) || downloaded.has(track.id) && busy } : undefined"
          />
        </template>
      </CatalogRow>
    </li>
  </UiTrackList>
</template>
