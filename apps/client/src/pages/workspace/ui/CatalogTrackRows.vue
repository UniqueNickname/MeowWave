<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { CatalogDestination, CatalogEntry, CatalogTrack, DiscoveryDestination, DownloadItem } from '../../../shared/platform'
import { Heart } from '@lucide/vue'
import { useI18n } from 'vue-i18n'
import { CatalogRow } from '../../../entities/catalog-entry'
import { TrackMenuButton, trackMenuTarget } from '../../../entities/playback-queue'
import { TrackDownloadButton } from '../../../features/manage-downloads'
import { UiIconButton } from '../../../shared/ui'

defineProps<{
  visibleTracks: Extract<CatalogEntry, { kind: 'recording' }>[]
  album?: string
  destination?: CatalogDestination
  downloadItems?: DownloadItem[]
  playing?: boolean
  activeRecordingId?: string
  sourcePlayback: boolean
  audioBusy: boolean
  audioResolving?: boolean
  likeSaving: boolean
  likesPending: boolean
  downloadedIds?: ReadonlySet<string>
  pendingIds?: ReadonlySet<string>
  downloadBusy?: boolean
  matchedIds: ReadonlySet<string>
}>()
defineEmits<{ play: [index: number]; openCatalog: [destination: CatalogDestination | DiscoveryDestination]; toggleLike: [recording: CatalogTrack]; download: [recording: CatalogTrack] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
</script>

<template>
  <li v-for="(item, index) in visibleTracks" :key="album ? index : item.recording.id">
    <CatalogRow
      :entry="item" :position="index + 1" :album="album" :download="downloadItems?.find(download => download.recording_id === item.recording.id)" :playing="playing" navigable :active="activeRecordingId === item.recording.id" :play-label="sourcePlayback ? t('trackPlay', { title: item.recording.title }) : undefined" :disabled="audioBusy"
      :resolving="audioResolving && activeRecordingId === item.recording.id"
      @play="$emit('play', index)" @open-artist="$emit('openCatalog', $event)">
      <template #actions>
        <UiIconButton
          v-if="item.recording.like" :disabled="likeSaving || item.recording.like.conflict" compact
          :label="t('trackLike', { title: item.recording.title })" :pressed="item.recording.like.active" :class="$style.like"
          @click="$emit('toggleLike', item.recording)"
        >
          <Heart :size="19" aria-hidden="true" />
        </UiIconButton>
        <TrackDownloadButton
          v-if="sourcePlayback" compact :title="item.recording.title" :downloaded="downloadedIds?.has(item.recording.id)"
          :downloading="pendingIds?.has(item.recording.id)" :disabled="downloadedIds?.has(item.recording.id) && (audioBusy || downloadBusy)"
          @download="$emit('download', item.recording)"
        />
        <TrackMenuButton :target="trackMenuTarget({ kind: 'catalog', recording: item.recording }, destination)" />
      </template>
      <template v-if="matchedIds.has(item.recording.id) || item.recording.like?.conflict || (item.recording.like?.pending && !likesPending)" #feedback>
        <small v-if="matchedIds.has(item.recording.id)">{{ t('musicMatchedSource') }}</small>
        <small v-if="item.recording.like?.conflict || (item.recording.like?.pending && !likesPending)">
          {{ t(item.recording.like.conflict ? 'likeNeedsReview' : 'likePending') }}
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
