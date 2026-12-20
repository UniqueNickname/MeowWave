<script setup lang="ts">
import { ref, watchEffect } from 'vue'
import { readArtistProfile, readArtworkOverride } from '../../../shared/platform'
import { readDiscoveryArtwork } from '../../../shared/platform/discovery'
import { UiArtistCard } from '../../../shared/ui'

const props = defineProps<{ id: string; name: string }>()
const artwork = ref<string | null>(null)
watchEffect((onCleanup) => {
  const { id } = props
  artwork.value = null
  let current = true
  onCleanup(() => { current = false })
  void (async () => {
    const override = await readArtworkOverride({ kind: 'artist', id }, false, false).catch(() => null)
    if (!current) return
    if (override?.artwork || override?.locked) {
      artwork.value = override.artwork
      return
    }
    const profile = await readArtistProfile(id, false).catch(() => null)
    if (!current || !profile?.artwork) return
    const image = await readDiscoveryArtwork(profile.artwork).catch(() => null)
    if (current) artwork.value = image
  })()
})
</script>

<template>
  <UiArtistCard :class="$style.artist" :title="name" :artwork="artwork" :interactive="false" />
</template>

<style module lang="scss">
.artist {
  inline-size: min(100%, 8.5rem);
  justify-self: center;
}
</style>
