<script setup lang="ts">
import type { PlaybackTrack } from '../../../entities/playback-queue'
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { QueuedDownload } from '../../../shared/platform/downloads'
import { computed, onScopeDispose } from 'vue'
import { useI18n } from 'vue-i18n'
import { useAlbumDownloadQueue } from '../../../features/discover-music'
import { ManualYoutubeDownloadDialog } from '../../../features/manage-downloads'
import { importDownloadFile } from '../../../shared/platform/downloads'
import { notify } from '../../../shared/ui'

const props = defineProps<{ track: Exclude<PlaybackTrack, { kind: 'external' }>; allowed: boolean }>()
const emit = defineEmits<{ close: [] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const queue = useAlbumDownloadQueue()
let disposed = false
onScopeDispose(() => { disposed = true })

const entry = computed(() => props.track.kind === 'catalog'
  ? { kind: 'catalog' as const, track: props.track.recording, album: props.track.album }
  : { kind: 'discovery' as const, track: props.track.track })
const item = computed<QueuedDownload>(() => {
  const value = entry.value
  return {
    operation_id: `manual:${value.kind}:${value.track.id}`,
    recording_id: value.kind === 'catalog' ? value.track.id : null,
    discovery_id: value.kind === 'discovery' ? value.track.id : null,
    title: value.track.title,
    artist: value.kind === 'catalog'
      ? value.track.artists.map(artist => artist.name).join(', ') || value.track.metadata?.artist_label
      : value.track.artist.name,
    album: value.kind === 'catalog' ? value.album : value.track.album?.title,
    duration_ms: value.track.duration_ms,
    phase: 'queued',
    error: null,
  }
})

function submitSource(id: string, ignoreDuration: boolean) {
  if (!props.allowed || disposed || !queue?.enqueueManualYoutube(entry.value, id, ignoreDuration)) return false
  notify.success(t('downloadReviewQueued'))
  return true
}

async function submitFile(vkId?: string, spotifyUrl?: string) {
  if (!props.allowed || disposed || !queue?.canChooseManualSource(entry.value)) throw new Error('stale')
  const operation = await importDownloadFile(item.value, vkId, spotifyUrl)
  if (!operation || disposed || !props.allowed) return false
  notify.success(t(vkId ? 'downloadReviewQueued' : 'downloadManualFileQueued'))
  return true
}
</script>

<template>
  <ManualYoutubeDownloadDialog
    :title="item.title" :item="item" :submit-source="submitSource" :submit-file="submitFile"
    @close="emit('close')"
  />
</template>
