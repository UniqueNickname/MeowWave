<script setup lang="ts">
import type { ArtistIdentity, CatalogDestination, DiscoveryDestination } from '../../../shared/platform'
import { UserRound } from '@lucide/vue'
import { ref, watch } from 'vue'
import { readDiscoveryArtwork } from '../../../shared/platform/discovery'
import { UiArtistCard, UiMediaListItem } from '../../../shared/ui'

const props = defineProps<{ artist: ArtistIdentity; active?: boolean; compact?: boolean; grid?: boolean }>()
const emit = defineEmits<{ open: [destination: CatalogDestination | DiscoveryDestination] }>()
const artwork = ref<string | null>(null)
watch(() => props.artist.artwork, (url, _, onCleanup) => {
  artwork.value = null
  if (!url) return
  let current = true
  onCleanup(() => { current = false })
  void readDiscoveryArtwork(url).then((value) => {
    if (current) artwork.value = value
  }).catch(() => { /* artwork is optional */ })
}, { immediate: true })

function open() {
  const artist = props.artist
  if (artist.discovery_id) emit('open', { kind: 'discovery', scope: 'artist', id: artist.discovery_id, title: artist.name, artwork: artwork.value })
  else emit('open', { kind: 'artist', id: artist.id, title: artist.name })
}
</script>

<template>
  <UiArtistCard v-if="grid" :title="artist.name" :artwork="artwork" @open="open" />
  <UiMediaListItem v-else :title="artist.name" :artwork="artwork" :active="active" :compact="compact" circle @open="open">
    <template #fallback>
      <UserRound :size="18" aria-hidden="true" />
    </template>
  </UiMediaListItem>
</template>
