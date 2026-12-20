<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { CatalogDestination, CatalogEntry, CatalogTrack, DiscoveryDestination, DownloadItem } from '../../../shared/platform'
import { Heart } from '@lucide/vue'
import { useI18n } from 'vue-i18n'
import { CatalogRow } from '../../../entities/catalog-entry'
import { TrackMenuButton, trackMenuTarget } from '../../../entities/playback-queue'
import { TrackDownloadButton, usePriorityDownloadRows } from '../../../features/manage-downloads'
import { UiIconButton } from '../../../shared/ui'

const props = defineProps<{
  visibleTracks: Extract<CatalogEntry, { kind: 'recording' }>[]
  album?: string
  localEntity?: boolean
  deviceSnapshot?: boolean
  destination?: CatalogDestination
  downloadItems?: DownloadItem[]
  playing?: boolean
  activeRecordingId?: string
  sourcePlayback: boolean
  audioBusy: boolean
  audioResolving?: boolean
  likeSaving: boolean
  likeState: (track: CatalogTrack) => CatalogTrack['like']
  likesPending: boolean
  downloadedIds?: ReadonlySet<string>
  pendingIds?: ReadonlySet<string>
  downloadBusy?: boolean
  matchedIds: ReadonlySet<string>
}>()
defineEmits<{ play: [index: number]; openCatalog: [destination: CatalogDestination | DiscoveryDestination]; toggleLike: [recording: CatalogTrack]; download: [recording: CatalogTrack] }>()
usePriorityDownloadRows(() => props.sourcePlayback ? props.visibleTracks.map(item => item.recording.id) : [])
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
</script>

<template>
  <li v-for="(item, index) in visibleTracks" :key="album ? index : item.recording.id">
    <CatalogRow
      :entry="item" :position="localEntity ? undefined : index + 1" :album="album" :local-artwork-only="localEntity || deviceSnapshot" :hide-placement="localEntity" :download="downloadItems?.find(download => download.recording_id === item.recording.id)" :playing="playing" navigable :active="activeRecordingId === item.recording.id" :play-label="sourcePlayback && (!deviceSnapshot || downloadedIds?.has(item.recording.id)) ? t('trackPlay', { title: item.recording.title }) : undefined" :disabled="audioBusy || (deviceSnapshot && !downloadedIds?.has(item.recording.id))"
      :resolving="audioResolving && activeRecordingId === item.recording.id"
      @play="$emit('play', index)" @open-artist="$emit('openCatalog', $event)"
    >
      <template #actions>
        <UiIconButton
          v-if="likeState(item.recording)" :disabled="likeSaving || likeState(item.recording)?.conflict" compact
          data-track-row-action="like" :label="t('trackLike', { title: item.recording.title })" :pressed="likeState(item.recording)?.active" :class="$style.like"
          @click="$emit('toggleLike', item.recording)"
        >
          <Heart :size="19" aria-hidden="true" />
        </UiIconButton>
        <TrackDownloadButton
          v-if="sourcePlayback && !deviceSnapshot" :title="item.recording.title" :recording-id="item.recording.id" row compact
          :downloaded="downloadedIds?.has(item.recording.id)" :downloading="pendingIds?.has(item.recording.id)"
          :disabled="downloadedIds?.has(item.recording.id) && (audioBusy || downloadBusy)"
          @download="$emit('download', item.recording)"
        />
      </template>
      <template #menu>
        <TrackMenuButton :target="trackMenuTarget({ kind: 'catalog', recording: item.recording, localOnly: deviceSnapshot }, destination)" />
      </template>
      <template v-if="matchedIds.has(item.recording.id) || likeState(item.recording)?.conflict || (likeState(item.recording)?.pending && !likesPending)" #feedback>
        <small v-if="matchedIds.has(item.recording.id)">{{ t('musicMatchedSource') }}</small>
        <small v-if="likeState(item.recording)?.conflict || (likeState(item.recording)?.pending && !likesPending)">
          {{ t(likeState(item.recording)?.conflict ? 'likeNeedsReview' : 'likePending') }}
        </small>
      </template>
    </CatalogRow>
  </li>
</template>

<style module lang="scss">
.like[aria-pressed='true'] svg {
  fill: currentcolor;
}
</style>
