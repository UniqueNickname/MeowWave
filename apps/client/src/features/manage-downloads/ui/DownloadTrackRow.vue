<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { DownloadItem } from '../../../shared/platform'
import { computed, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { TrackMenuButton } from '../../../entities/playback-queue'
import { readCatalogArtwork } from '../../../shared/platform/catalog'
import { UiTrackRow } from '../../../shared/ui'
import TrackDownloadButton from './TrackDownloadButton.vue'

const props = defineProps<{ item: DownloadItem; position: number; active?: boolean; playing?: boolean; audioBusy: boolean; downloadBusy?: boolean }>()
defineEmits<{ play: []; remove: [] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const artwork = ref<string | null>(null)
const duration = computed(() => {
  const seconds = Math.floor(props.item.duration_ms / 1000)
  return `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, '0')}`
})
watch([() => props.item.recording_id, () => props.item.artwork_key], async ([id, key], _, onCleanup) => {
  let current = true
  onCleanup(() => { current = false })
  artwork.value = null
  let image = await readCatalogArtwork('recording', id).catch(() => null)
  if (!image && key && !key.startsWith('https://') && current) {
    image = await readCatalogArtwork('release', key).catch(() => null)
  }
  if (current) artwork.value = image
}, { immediate: true })
</script>

<template>
  <UiTrackRow
    :title="item.title" :subtitle="item.artist ?? undefined" :album="item.album ?? undefined"
    :artwork="artwork" :position="position" :active="active" :playing="playing" :duration="duration"
    :play-label="t('downloadPlayTrack', { title: item.title })" :disabled="audioBusy" @play="$emit('play')"
  >
    <template #actions>
      <TrackDownloadButton compact :title="item.title" downloaded :disabled="audioBusy || downloadBusy" @download="$emit('remove')" />
      <TrackMenuButton :target="{ title: item.title, recordingId: item.recording_id, artistText: item.artist ?? undefined }" />
    </template>
  </UiTrackRow>
</template>
