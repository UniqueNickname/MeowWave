<script setup lang="ts">
import type { CatalogDestination, CatalogEntry, DiscoveryDestination } from '../../../shared/platform'
import { ref, watch } from 'vue'
import { artworkChoiceRevision, readArtworkOverride } from '../../../shared/platform'
import { readCatalogArtwork, releaseDestination } from '../../../shared/platform/catalog'
import { readDiscoveryArtwork } from '../../../shared/platform/discovery'
import { UiMediaListItem } from '../../../shared/ui'

const props = defineProps<{ entry: Extract<CatalogEntry, { kind: 'release' }>; active?: boolean; compact?: boolean }>()
defineEmits<{ open: [destination: CatalogDestination | DiscoveryDestination] }>()
const artwork = ref<string | null>(null)
watch([() => props.entry.release.id, () => props.entry.release.discovery_artwork, () => artworkChoiceRevision({ kind: 'release', id: props.entry.release.id })], ([id, url], _, onCleanup) => {
  artwork.value = null
  let current = true
  onCleanup(() => { current = false })
  void (async () => {
    if (!url) return readCatalogArtwork('release', id)
    const selected = await readArtworkOverride({ kind: 'release', id }, false, false).catch(() => null)
    return selected?.artwork || selected?.locked ? selected.artwork : readDiscoveryArtwork(url)
  })().then((value) => {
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
