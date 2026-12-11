<script setup lang="ts">
import type { CatalogDestination, CatalogEntry } from '../../../shared/platform'
import { ref, watch } from 'vue'
import { readCatalogArtwork } from '../../../shared/platform/catalog'
import { UiMediaListItem } from '../../../shared/ui'

const props = defineProps<{ entry: Extract<CatalogEntry, { kind: 'release' }>; active?: boolean; compact?: boolean }>()
defineEmits<{ open: [destination: CatalogDestination] }>()
const artwork = ref<string | null>(null)
watch(() => props.entry.release.id, (id, _, onCleanup) => {
  artwork.value = null
  let current = true
  onCleanup(() => { current = false })
  void readCatalogArtwork('release', id).then((value) => {
    if (current) artwork.value = value
  }).catch(() => { /* artwork is optional */ })
}, { immediate: true })
</script>

<template>
  <UiMediaListItem
    :title="entry.release.title" :subtitle="entry.release.artists.map(artist => artist.name).join(', ')"
    :artwork="artwork" :active="active" :compact="compact"
    @open="$emit('open', { kind: 'release', id: entry.release.id, title: entry.release.title, groupId: entry.release.group_id, artist: entry.release.artists.map(artist => artist.name).join(', '), year: entry.release.release_date?.slice(0, 4) })"
  />
</template>
