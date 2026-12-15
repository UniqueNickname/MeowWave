<script setup lang="ts">
import type { PlaybackTrack } from '../../../entities/playback-queue'
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { CatalogDestination, CatalogTrack, DiscoveryDestination } from '../../../shared/platform'
import { Heart } from '@lucide/vue'
import { useI18n } from 'vue-i18n'
import { CatalogRow } from '../../../entities/catalog-entry'
import { TrackMenuButton, trackMenuTarget } from '../../../entities/playback-queue'
import { UiIconButton, UiTrackList } from '../../../shared/ui'
import { TrackDownloadButton } from '../../manage-downloads'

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
  download: [track: CatalogTrack]
  open: [destination: CatalogDestination | DiscoveryDestination]
}>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })

function play(id: string) {
  const tracks: PlaybackTrack[] = props.tracks.filter(track => !props.offline || props.downloaded.has(track.id))
    .map(recording => ({ kind: 'catalog', recording, searchUnregistered: true }))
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
          <TrackDownloadButton
            v-if="enabled" :title="track.title" :downloaded="downloaded.has(track.id)" compact
            :downloading="pending?.has(track.id)" :disabled="offline && !downloaded.has(track.id) || downloaded.has(track.id) && busy" @download="$emit('download', track)"
          />
          <TrackMenuButton :target="trackMenuTarget({ kind: 'catalog', recording: track, searchUnregistered: true })" />
        </template>
      </CatalogRow>
    </li>
  </UiTrackList>
</template>
