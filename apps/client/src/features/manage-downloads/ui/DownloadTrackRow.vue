<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { DownloadItem } from '../../../shared/platform'
import { Pause, Play, Trash2 } from '@lucide/vue'
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { TrackMenuButton } from '../../../entities/playback-queue'
import { UiIconButton } from '../../../shared/ui'
import DownloadRow from './DownloadRow.vue'

const props = defineProps<{ item: DownloadItem; availability: 'checking' | 'missing' | 'ready'; active?: boolean; playing?: boolean; audioBusy: boolean; downloadBusy?: boolean }>()
defineEmits<{ play: []; remove: [] }>()
const { t, locale } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const isPlaying = computed(() => Boolean(props.active && props.playing))
const saved = computed(() => props.item.saved_at ? new Date(props.item.saved_at * 1000) : undefined)
const date = computed(() => saved.value && new Intl.DateTimeFormat(locale.value, { dateStyle: 'medium', timeStyle: 'short' }).format(saved.value))
const label = computed(() => props.availability === 'ready' ? 'download_ready'
  : props.availability === 'missing' ? 'deviceFileMissing' : 'downloadsInventoryChecking')
const sourceLabel = computed(() => {
  const details = props.item.file_details
  const provider = details?.origin?.provider ?? details?.legacy_provider
  if (provider) return t(`sources.names.${provider}`)
  if (details?.delivery === 'local_import') return t('fileSource.delivery.local_import')
  return t('fileSource.unknown')
})
const size = computed(() => (props.item.size_bytes / 1048576).toFixed(1))
</script>

<template>
  <DownloadRow
    :title="item.title" :artist="item.artist" :album="item.album" :artwork-key="item.artwork_key"
    :recording-id="item.recording_id" :duration-ms="item.duration_ms" :status="t(label)" :tone="availability === 'ready' ? 'ready' : availability === 'missing' ? 'error' : undefined" :selected="active" known-metadata
    :aria-current="active ? 'true' : undefined"
  >
    <time v-if="saved" :datetime="saved.toISOString()">{{ date }}</time>
    <span>{{ t('downloadBytes', { size }) }}</span>
    <span v-if="availability === 'ready'">{{ t('fileSource.saved', { source: sourceLabel }) }}</span>
    <template #actions>
      <UiIconButton
        compact :label="t(isPlaying ? 'trackPause' : 'downloadPlayTrack', { title: item.title })"
        :disabled="audioBusy || (!isPlaying && availability !== 'ready')" @click="$emit('play')"
      >
        <Pause v-if="isPlaying" :size="17" aria-hidden="true" />
        <Play v-else :size="17" aria-hidden="true" />
      </UiIconButton>
      <UiIconButton compact :label="t('trackRemoveDownload', { title: item.title })" :disabled="audioBusy || downloadBusy" @click="$emit('remove')">
        <Trash2 :size="17" aria-hidden="true" />
      </UiIconButton>
      <TrackMenuButton :target="{ title: item.title, recordingId: item.recording_id, artistText: item.artist ?? undefined }" />
    </template>
  </DownloadRow>
</template>
