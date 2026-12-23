<script setup lang="ts">
import type { CatalogTrack } from '../../../shared/platform'
import type { RecommendationStation } from '../../../shared/platform/recommendations'
import { Music2 } from '@lucide/vue'
import { computed, ref, watch } from 'vue'
import { readCatalogArtwork } from '../../../shared/platform/catalog'
import { readDiscoveryArtwork } from '../../../shared/platform/discovery'
import { mixArtworkTracks, snapshotArtworkOrder } from '../model/dailyMixSummary'

const props = defineProps<{ tracks?: CatalogTrack[]; stations?: RecommendationStation[]; releases?: { id: string; discovery_artwork?: string | null }[]; seed: string; compact?: boolean; cascade?: 'compact' | 'shelf' | 'large' | 'header'; images?: readonly (string | null)[]; offline?: boolean }>()
const emit = defineEmits<{ imageError: [index: number, image: string] }>()
const tiles = computed(() => props.images !== undefined ? [] : props.stations
  ? props.stations.slice(0, 4).map(station => ({ kind: station.seed_kind, id: station.seed_id, url: station.artwork_url }))
  : props.releases
    ? snapshotArtworkOrder(props.releases, props.seed).slice(0, 4).map(release => ({ kind: 'release' as const, id: release.id, url: release.discovery_artwork }))
    : mixArtworkTracks(props.tracks ?? [], props.seed).map(track => ({ kind: 'recording' as const, id: track.id, url: track.metadata?.artwork_url })))
const identity = computed(() => JSON.stringify([tiles.value, props.offline]))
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
    const local = tile.kind === 'artist' && props.cascade !== 'header' ? null : await readCatalogArtwork(tile.kind, tile.id, false, Boolean(props.offline)).catch(() => null)
    return local ?? (tile.url ? await readDiscoveryArtwork(tile.url, Boolean(props.offline)).catch(() => null) : null)
  })).then((images) => {
    if (active) artwork.value = images
  })
}, { immediate: true })
</script>

<template>
  <span :data-artwork-cascade="cascade" :class="[$style.collage, { [$style.compact]: compact, [$style.cascade]: cascade, [$style['cascade-compact']]: cascade === 'compact', [$style['cascade-large']]: cascade === 'large', [$style['cascade-header']]: cascade === 'header' }]" aria-hidden="true">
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

@media (width > 46rem) {
  :global(:root[data-ambient-desktop]) .cascade {
    --cascade-side: 84px;
    --cascade-shift: 28px;

    display: flex;
    align-items: center;
    justify-content: center;
    overflow: visible;
    border-radius: var(--radius-artwork);
  }

  :global(:root[data-ambient-desktop]) .cascade-compact {
    --cascade-side: 64px;
    --cascade-shift: 22px;

    inline-size: calc(var(--cascade-side) + 2 * var(--cascade-shift));
    block-size: var(--cascade-side);
    aspect-ratio: auto;
  }

  :global(:root[data-ambient-desktop]) .cascade-large {
    --cascade-side: 130px;
    --cascade-shift: 44px;
  }

  :global(:root[data-ambient-desktop]) .cascade-header {
    --cascade-side: 184px;
    --cascade-shift: 64px;

    inline-size: calc(var(--cascade-side) + 2 * var(--cascade-shift));
    block-size: var(--cascade-side);
    aspect-ratio: auto;
  }

  :global(:root[data-ambient-desktop]) .cascade .tile {
    position: relative;
    flex: none;
    inline-size: var(--cascade-side);
    block-size: var(--cascade-side);
    border: 1px solid var(--glass-border);
    border-radius: var(--radius-artwork);
    box-shadow: -2px 0 6px rgb(9 13 33 / 35%);
  }

  :global(:root[data-ambient-desktop]) .cascade .tile + .tile {
    margin-inline-start: calc(var(--cascade-shift) - var(--cascade-side));
  }

  :global(:root[data-ambient-desktop]) .cascade .tile:nth-child(n + 4) {
    display: none;
  }
}

@media (46rem < width <= 77rem) {
  :global(:root[data-ambient-desktop]) .cascade-header {
    --cascade-side: 130px;
    --cascade-shift: 44px;
  }
}
</style>
