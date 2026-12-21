<script setup lang="ts">
import type { PlaybackTrack } from '../../../entities/playback-queue'
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { CatalogNavigationDestination } from '../../../shared/platform'
import type { ArtistDownloadRow } from '../model/useArtistDownloadCollection'
import { useI18n } from 'vue-i18n'
import { CatalogRow } from '../../../entities/catalog-entry'
import { catalogPlaybackTracks, TrackMenuButton, trackMenuTarget } from '../../../entities/playback-queue'
import { UiCollectionActions, UiTrackList } from '../../../shared/ui'

const props = defineProps<{
  rows: ArtistDownloadRow[]
  playing?: boolean
  activeRecordingId?: string
  sourcePlayback: boolean
  audioBusy: boolean
}>()
const emit = defineEmits<{ open: [destination: CatalogNavigationDestination]; play: [tracks: PlaybackTrack[], index: number, shuffled?: boolean] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
function play(index: number, shuffled = false) {
  if (!props.sourcePlayback || props.audioBusy || !props.rows[index]) return
  emit('play', catalogPlaybackTracks(props.rows.map(row => row.entry.recording), { localOnly: true }), index, shuffled)
}
</script>

<template>
  <section :aria-label="t('artistDownloaded')">
    <h2>{{ t('artistDownloaded') }}</h2>
    <template v-if="rows.length">
      <UiCollectionActions :playable="sourcePlayback" :busy="audioBusy" @play="play(0, $event)" />
      <UiTrackList>
        <CatalogRow
          v-for="(row, index) in rows" :key="row.item.recording_id"
          :entry="row.entry" :position="index + 1" :download="row.item" local-artwork-only navigable
          :active="activeRecordingId === row.item.recording_id" :playing="playing" :disabled="audioBusy"
          :play-label="sourcePlayback ? t('trackPlay', { title: row.entry.recording.title }) : undefined"
          @play="play(index)" @open-artist="$emit('open', $event)"
        >
          <template #menu>
            <TrackMenuButton :target="trackMenuTarget({ kind: 'catalog', recording: row.entry.recording, localOnly: true })" />
          </template>
        </CatalogRow>
      </UiTrackList>
    </template>
    <p v-else>
      {{ t('artistDownloadedEmpty') }}
    </p>
  </section>
</template>
