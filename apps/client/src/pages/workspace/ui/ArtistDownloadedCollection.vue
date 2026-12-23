<script setup lang="ts">
import type { PlaybackTrack } from '../../../entities/playback-queue'
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { CatalogNavigationDestination, DownloadItem } from '../../../shared/platform'
import type { ArtistDownloadRow } from '../model/useArtistDownloadCollection'
import { useI18n } from 'vue-i18n'
import { CatalogRow } from '../../../entities/catalog-entry'
import { catalogPlaybackTracks, PlaybackLikeButton, TrackMenuButton, trackMenuTarget } from '../../../entities/playback-queue'
import { TrackDownloadButton } from '../../../features/manage-downloads'
import { UiCollectionActions, UiTrackList } from '../../../shared/ui'

const props = defineProps<{
  rows: ArtistDownloadRow[]
  playing?: boolean
  activeRecordingId?: string
  sourcePlayback: boolean
  audioBusy: boolean
  downloadBusy?: boolean
  offline: boolean
}>()
const emit = defineEmits<{ open: [destination: CatalogNavigationDestination]; play: [tracks: PlaybackTrack[], index: number, shuffled?: boolean]; removeDownload: [item: DownloadItem] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
function play(index: number, shuffled = false) {
  if (!props.sourcePlayback || props.audioBusy || !props.rows[index]) return
  emit('play', catalogPlaybackTracks(props.rows.map(row => row.entry.recording), { localOnly: true }), index, shuffled)
}
</script>

<template>
  <section data-catalog-layout="artist" :aria-label="t('artistDownloaded')">
    <h2 :class="$style.heading">
      {{ t('artistDownloaded') }}
    </h2>
    <template v-if="rows.length">
      <UiCollectionActions header-target="artist-header-actions" :playable="sourcePlayback" :busy="audioBusy" @play="play(0, $event)" />
      <UiTrackList>
        <li v-for="(row, index) in rows" :key="row.item.recording_id">
          <CatalogRow
            :entry="row.entry" :position="index + 1" :download="row.item" :album-artwork="row.albumArtwork" :local-artwork-only="offline" navigable
            :active="activeRecordingId === row.item.recording_id" :playing="playing" :disabled="audioBusy"
            :play-label="sourcePlayback ? t('trackPlay', { title: row.entry.recording.title }) : undefined"
            @play="play(index)" @open-artist="$emit('open', $event)"
          >
            <template #actions>
              <TrackDownloadButton
                :title="row.entry.recording.title" :recording-id="row.item.recording_id" :audio="row.item.file_details?.audio" row compact downloaded
                :disabled="!sourcePlayback || audioBusy || downloadBusy" @download="$emit('removeDownload', row.item)"
              />
              <PlaybackLikeButton :track="{ kind: 'catalog', recording: row.entry.recording, localOnly: true }" show-unavailable />
            </template>
            <template #menu>
              <TrackMenuButton :target="trackMenuTarget({ kind: 'catalog', recording: row.entry.recording, localOnly: true })" />
            </template>
          </CatalogRow>
        </li>
      </UiTrackList>
    </template>
    <p v-else>
      {{ t('artistDownloadedEmpty') }}
    </p>
  </section>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.heading {
  display: flex;
  align-items: center;
  min-block-size: var(--control-size-compact);
  margin-block: 0 var(--space-sm);

  @include type.text-style(lead);
  @include type.text-weight(bold);
}

@media (width > 46rem) {
  :global(:root[data-ambient-desktop]) .heading {
    min-block-size: 44px;
  }
}
</style>
