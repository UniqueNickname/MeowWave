<script setup lang="ts">
import type { CatalogTrack } from '../../../shared/platform'
import type { RecommendationStation } from '../../../shared/platform/recommendations'
import { Music2 } from '@lucide/vue'
import { computed, ref, watch } from 'vue'
import { readCatalogArtwork } from '../../../shared/platform/catalog'
import { readDiscoveryArtwork } from '../../../shared/platform/discovery'
import { mixArtworkTracks, snapshotArtworkOrder } from '../model/dailyMixSummary'

const props = defineProps<{ tracks?: CatalogTrack[]; stations?: RecommendationStation[]; releases?: { id: string; discovery_artwork?: string | null }[]; seed: string; compact?: boolean; images?: readonly (string | null)[] }>()
const emit = defineEmits<{ imageError: [index: number, image: string] }>()
const tiles = computed(() => props.images !== undefined ? [] : props.stations
  ? props.stations.slice(0, 4).map(station => ({ kind: station.seed_kind, id: station.seed_id, url: station.artwork_url }))
  : props.releases
    ? snapshotArtworkOrder(props.releases, props.seed).slice(0, 4).map(release => ({ kind: 'release' as const, id: release.id, url: release.discovery_artwork }))
    : mixArtworkTracks(props.tracks ?? [], props.seed).map(track => ({ kind: 'recording' as const, id: track.id, url: track.metadata?.artwork_url })))
const identity = computed(() => JSON.stringify(tiles.value))
const artwork = ref<(string | null)[]>([])
const displayed = computed(() => props.images ?? artwork.value)

function imageFailed(index: number) {
  const image = displayed.value[index]
  if (!image) return
  if (props.images !== undefined) emit('imageError', index, image)
  else artwork.value[index] = null
}
watch(identity, (_, __, onCleanup) => {
  artwork.value = []
  let active = true
  onCleanup(() => { active = false })
  void Promise.all(tiles.value.map(async (tile) => {
    const local = tile.kind === 'artist' ? null : await readCatalogArtwork(tile.kind, tile.id).catch(() => null)
    return local ?? (tile.url ? await readDiscoveryArtwork(tile.url).catch(() => null) : null)
  })).then((images) => {
    if (active) artwork.value = images
  })
}, { immediate: true })
</script>

<template>
  <span :class="[$style.collage, { [$style.compact]: compact }]" aria-hidden="true">
    <span v-for="index in 4" :key="index" :class="$style.tile">
      <img v-if="displayed[index - 1]" :src="displayed[index - 1] ?? undefined" alt="" @error="imageFailed(index - 1)">
      <Music2 v-else :size="18" />
    </span>
  </span>
</template>

<style module lang="scss">
.collage {
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  grid-template-rows: repeat(2, minmax(0, 1fr));
  inline-size: 100%;
  aspect-ratio: 1;
  overflow: hidden;
  border-radius: var(--radius-control);
}

.compact {
  inline-size: 5rem;
}

.tile {
  display: grid;
  place-items: center;
  overflow: hidden;
  background: var(--color-field);
  color: var(--color-text-muted);
}

.tile img {
  inline-size: 100%;
  block-size: 100%;
  object-fit: cover;
}
</style>
