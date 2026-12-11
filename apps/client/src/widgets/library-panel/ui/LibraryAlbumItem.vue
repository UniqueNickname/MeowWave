<script setup lang="ts">
import type { CatalogDestination, CatalogEntry, DiscoveryDestination } from '../../../shared/platform'
import { ref, watch } from 'vue'
import { readCatalogArtwork, releaseDestination } from '../../../shared/platform/catalog'
import { readDiscoveryArtwork } from '../../../shared/platform/discovery'
import { UiMediaListItem } from '../../../shared/ui'

const props = defineProps<{ entry: Extract<CatalogEntry, { kind: 'release' }>; active?: boolean; compact?: boolean }>()
defineEmits<{ open: [destination: CatalogDestination | DiscoveryDestination] }>()
const artwork = ref<string | null>(null)
watch([() => props.entry.release.id, () => props.entry.release.discovery_artwork], ([id, url], _, onCleanup) => {
  artwork.value = null
  let current = true
  onCleanup(() => { current = false })
  void (url ? readDiscoveryArtwork(url) : readCatalogArtwork('release', id)).then((value) => {
    if (current) artwork.value = value
  }).catch(() => { /* artwork is optional */ })
}, { immediate: true })
</script>

<template>
  <UiMediaListItem
    :title="entry.release.title" :subtitle="entry.release.artists.map(artist => artist.name).join(', ')"
    :artwork="artwork" :active="active" :compact="compact"
    @open="$emit('open', releaseDestination(entry.release, artwork))"
  />
</template>
