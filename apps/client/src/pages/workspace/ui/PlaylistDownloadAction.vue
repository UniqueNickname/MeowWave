<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { CatalogTrack, PlaylistItem } from '../../../shared/platform'
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { useAlbumDownloadQueue } from '../../../features/discover-music'
import { TrackDownloadButton } from '../../../features/manage-downloads'
import { notify } from '../../../shared/ui'

const props = defineProps<{
  title: string
  items: readonly PlaylistItem[]
  complete?: readonly PlaylistItem[]
  remaining: boolean
  disabled: boolean
  downloadedIds?: ReadonlySet<string>
  pendingIds?: ReadonlySet<string>
  loadAll: () => Promise<PlaylistItem[]>
}>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const queue = useAlbumDownloadQueue()

function entries(items: readonly PlaylistItem[]) {
  const tracks = new Map<string, CatalogTrack>()
  for (const { recording } of items) {
    if (recording) tracks.set(recording.id, recording)
  }
  return Array.from(tracks.values(), track => ({ kind: 'catalog' as const, track, album: track.metadata?.album_title }))
}

const tracks = computed(() => entries(props.complete ?? props.items))
const count = computed(() => tracks.value.filter(({ track }) => props.downloadedIds?.has(track.id)).length)
const total = computed(() => props.complete?.every(item => item.recording) ? tracks.value.length : undefined)
const downloaded = computed(() => total.value !== undefined && total.value > 0 && count.value === total.value)
const downloading = computed(() => tracks.value.some(entry => queue?.pending(entry) || props.pendingIds?.has(entry.track.id)))

function download() {
  if (!queue || props.disabled || downloaded.value || downloading.value) return
  const initial = entries(props.complete ?? props.items)
  const remaining = !props.complete && props.remaining
  const all = remaining ? props.loadAll() : Promise.resolve([])
  void queue.enqueuePages(initial, remaining ? 'remaining' : null, async () => ({
    entries: entries(await all), next: null,
  }), () => notify.error(t('playlistLoadError')))
}
</script>

<template>
  <template v-if="queue && (tracks.length || remaining)">
    <TrackDownloadButton
      :title="title" :downloaded="downloaded" :downloading="downloading"
      :disabled="disabled || downloaded" @download="download"
    />
    <span v-if="count" :class="$style.progress" role="status">
      {{ downloaded ? t('playlistDownloadComplete') : total === undefined ? t('albumDownloadCount', { count }) : t('albumDownloadProgress', { count, total }) }}
    </span>
  </template>
</template>

<style module lang="scss">
.progress {
  color: var(--color-text-secondary);
  font-size: 0.8125rem;
  font-variant-numeric: tabular-nums;
}
</style>
