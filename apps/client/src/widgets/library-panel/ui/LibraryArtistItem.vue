<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { ArtistIdentity, CatalogDestination, DiscoveryDestination } from '../../../shared/platform'
import { UserRound } from '@lucide/vue'
import { ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { artworkChoiceRevision, readArtworkOverride } from '../../../shared/platform'
import { readDiscoveryArtwork } from '../../../shared/platform/discovery'
import { UiArtistCard, UiMediaListItem } from '../../../shared/ui'

const props = defineProps<{ artist: ArtistIdentity; active?: boolean; compact?: boolean; grid?: boolean }>()
const emit = defineEmits<{ open: [destination: CatalogDestination | DiscoveryDestination] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const artwork = ref<string | null>(null)
watch([() => props.artist.id, () => props.artist.artwork, () => artworkChoiceRevision({ kind: 'artist', id: props.artist.id })], ([id, url], _, onCleanup) => {
  artwork.value = null
  let current = true
  onCleanup(() => { current = false })
  void (async () => {
    const selected = await readArtworkOverride({ kind: 'artist', id }, false, false).catch(() => null)
    if (selected?.artwork || selected?.locked) return selected.artwork
    return url ? readDiscoveryArtwork(url) : null
  })().then((value) => {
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
  <UiMediaListItem v-else :class="$style.artist" :title="artist.name" :subtitle="t('catalogArtist')" :artwork="artwork" :active="active" :compact="compact" @open="open">
    <template #fallback>
      <UserRound :size="18" aria-hidden="true" />
    </template>
  </UiMediaListItem>
</template>

<style module lang="scss">
.artist {
  --library-item-artwork-radius: var(--ag-library-artist-radius, calc(var(--radius-artwork) * 0.65));
}
</style>
