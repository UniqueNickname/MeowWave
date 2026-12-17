<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { CatalogTrack } from '../../../shared/platform'
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { useAlbumDownloadQueue } from '../../../features/discover-music'
import { CollectionDownloadButton } from '../../../features/manage-downloads'
import { notify } from '../../../shared/ui'

const props = defineProps<{ snapshotId: string; title: string; tracks: CatalogTrack[]; count: number; offline: boolean }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const queue = useAlbumDownloadQueue()
const id = computed(() => `snapshot:${props.snapshotId}`)
const complete = computed(() => props.tracks.length > 0 && props.count === props.tracks.length)

function download() {
  if (!queue || props.offline || complete.value || queue.active(id.value) || !props.tracks.length) return
  const rows = props.tracks.map(track => ({ kind: 'catalog' as const, track, album: track.metadata?.album_title }))
  void queue.enqueuePages(
    rows, null, async () => ({ entries: [], next: null }),
    () => notify.error(t('recommendationLoadError')), { id: id.value, title: props.title },
  )
}
</script>

<template>
  <CollectionDownloadButton
    v-if="queue" :title="title" :complete="complete" :active="queue.active(id)"
    :disabled="offline" :count="count" :total="tracks.length"
    @download="download" @cancel="queue.cancelCollection(id)"
  />
</template>
