<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { DownloadItem } from '../../../shared/platform'
import { Pause, Play, Trash2 } from '@lucide/vue'
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { TrackMenuButton } from '../../../entities/playback-queue'
import { UiIconButton } from '../../../shared/ui'
import DownloadRow from './DownloadRow.vue'

const props = defineProps<{ item: DownloadItem; active?: boolean; playing?: boolean; audioBusy: boolean; downloadBusy?: boolean }>()
defineEmits<{ play: []; remove: [] }>()
const { t, locale } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const isPlaying = computed(() => Boolean(props.active && props.playing))
const saved = computed(() => props.item.saved_at ? new Date(props.item.saved_at * 1000) : undefined)
const date = computed(() => saved.value && new Intl.DateTimeFormat(locale.value, { dateStyle: 'medium', timeStyle: 'short' }).format(saved.value))
const size = computed(() => (props.item.size_bytes / 1048576).toFixed(1))
const duration = computed(() => {
  const seconds = Math.floor(props.item.duration_ms / 1000)
  return `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, '0')}`
})
</script>

<template>
  <DownloadRow
    :title="item.title" :artist="item.artist" :album="item.album" :artwork-key="item.artwork_key"
    :recording-id="item.recording_id" :status="t('download_ready')" tone="ready" :selected="active"
    :aria-current="active ? 'true' : undefined"
  >
    <time v-if="saved" :datetime="saved.toISOString()">{{ date }}</time>
    <span>{{ duration }}</span>
    <span>{{ t('downloadBytes', { size }) }}</span>
    <template #actions>
      <UiIconButton
        compact :label="t(isPlaying ? 'trackPause' : 'downloadPlayTrack', { title: item.title })"
        :disabled="audioBusy" @click="$emit('play')"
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
