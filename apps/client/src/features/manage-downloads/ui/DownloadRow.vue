<script setup lang="ts">
import { Check, Music2 } from '@lucide/vue'
import { computed, ref, watch } from 'vue'
import { queueRowArtwork, rowArtworkCache, useRowVisibility, useTrackMetadata, useTrackMetadataStore } from '../../../entities/catalog-entry'
import { readCatalogArtwork } from '../../../shared/platform/catalog'
import { readDiscoveryArtwork } from '../../../shared/platform/discovery'

const props = defineProps<{
  title: string
  artist?: string | null
  album?: string | null
  artworkKey?: string | null
  recordingId?: string | null
  durationMs?: number | null
  status: string
  tone?: 'active' | 'ready' | 'error'
  selected?: boolean
  knownMetadata?: boolean
}>()
const track = useTrackMetadata(() => !props.knownMetadata && props.recordingId ? {
  id: props.recordingId, title: props.title, artists: [], version_kind: 'unknown',
} : undefined)
const duration = computed(() => {
  const ms = track.value?.duration_ms ?? props.durationMs
  if (ms == null || !Number.isFinite(ms) || ms <= 0) return undefined
  const seconds = Math.floor(ms / 1000)
  return `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, '0')}`
})
const metadata = computed(() => [
  track.value?.artists.map(artist => artist.name).join(', ') || track.value?.metadata?.artist_label || props.artist,
  track.value?.metadata?.album_title ?? props.album,
  duration.value,
].filter(Boolean).join(' · '))
const artwork = ref<string | null>(null)
const row = ref<HTMLElement | null>(null)
const visible = useRowVisibility(row)
const store = useTrackMetadataStore()
const owner = store ?? {}
const profile = () => store?.scope() ?? ''
watch([() => props.recordingId, () => track.value?.metadata?.artwork_url ?? props.artworkKey, profile, visible],
  async ([id, key, scope, shown], previous, onCleanup) => {
    const url = key?.startsWith('https://') ? key : undefined
    const cover = rowArtworkCache(owner, scope)
    const cacheKey = JSON.stringify(['recording', id, url ?? key])
    if (!previous || previous[0] !== id || previous[1] !== key || previous[2] !== scope) artwork.value = null
    const existing = cover.get(cacheKey)
    if (existing) {
      artwork.value = existing
      return
    }
    if (!shown || (!id && !key)) return
    let current = true
    onCleanup(() => { current = false })
    const relevant = () => current && profile() === scope
    const image = await queueRowArtwork(async () => {
      const local = id ? await readCatalogArtwork('recording', id).catch(() => null) : null
      if (local || !relevant()) return local
      if (url) return readDiscoveryArtwork(url).catch(() => null)
      return key ? readCatalogArtwork('release', key).catch(() => null) : null
    }, relevant)
    if (!image || !relevant()) return
    cover.set(cacheKey, image)
    artwork.value = image
  }, { immediate: true })
</script>

<template>
  <div ref="row" :class="[$style.row, tone && $style[tone], { [$style.selected]: selected }]">
    <div :class="$style.cover">
      <img v-if="artwork" :src="artwork" alt="" loading="lazy" @error="artwork = null">
      <Music2 v-else :size="21" aria-hidden="true" />
    </div>
    <div :class="$style.body">
      <strong :class="$style.title">{{ track?.title ?? title }}</strong>
      <span v-if="metadata" :class="$style.metadata">{{ metadata }}</span>
      <div :class="$style.details">
        <span :class="$style.badge">
          <Check v-if="tone === 'ready'" :size="13" aria-hidden="true" />
          {{ status }}
        </span>
        <slot />
      </div>
      <slot name="feedback" />
    </div>
    <div v-if="$slots.actions" :class="$style.actions">
      <slot name="actions" />
    </div>
  </div>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.row {
  display: grid;
  grid-template-columns: auto minmax(0, 1fr) auto;
  align-items: start;
  gap: var(--space-sm) var(--space-md);
  min-inline-size: 0;
  padding: var(--space-sm);
  border: var(--border-width) solid transparent;
  border-radius: var(--radius-control);
}

.row:hover, .row:focus-within, .selected {
  background: var(--color-hover);
}

.active {
  border-color: var(--color-panel-border);
  background: var(--color-elevated);
}

.cover {
  position: relative;
  display: grid;
  place-items: center;
  inline-size: clamp(2.75rem, 8vw, 3.5rem);
  aspect-ratio: 1;
  overflow: hidden;
  border-radius: calc(var(--radius-control) * 0.75);
  background: var(--color-field);
  color: var(--color-text-secondary);
}

.cover img {
  inline-size: 100%;
  block-size: 100%;
  object-fit: cover;
}

.body {
  display: grid;
  justify-items: start;
  gap: var(--space-xs);
  min-inline-size: 0;
  padding-block: 0.0625rem;
}

.title, .metadata {
  overflow-wrap: anywhere;
}

.title {
  @include type.text-style(track-title);
}

.metadata {
  color: var(--color-text-secondary);

  @include type.text-style(secondary);
}

.details {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--space-xs) var(--space-sm);
  color: var(--color-text-muted);

  @include type.text-style(compact);
  @include type.text-tabular;
}

.badge {
  display: inline-flex;
  align-items: center;
  gap: var(--space-xs);
  padding: 0.125rem var(--space-sm);
  border-radius: var(--radius-pill);
  background: var(--color-field);
  color: var(--color-text-secondary);

  @include type.text-weight(bold);
}

.ready .badge, .active .badge {
  background: var(--color-selected);
  color: var(--color-accent);
}

.error .badge {
  background: color-mix(in srgb, var(--color-error) 12%, var(--color-surface));
  color: var(--color-error);
}

.actions {
  display: flex;
  align-self: center;
  align-items: center;
  gap: var(--space-xs);
}

@media (width <= 38rem) {
  .row {
    column-gap: var(--space-sm);
    padding-inline: var(--space-xs);
  }
}

@container (max-width: 25rem) {
  .row {
    grid-template-columns: auto minmax(0, 1fr);
  }

  .actions {
    grid-column: 2;
    justify-self: end;
  }
}
</style>
