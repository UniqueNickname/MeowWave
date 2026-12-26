<script setup lang="ts">
import { Check, CircleAlert, Music2 } from '@lucide/vue'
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
  source?: string
  sourceDescription?: string
  sourceDetail?: string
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
    <div :class="$style.identity">
      <div :class="$style.cover">
        <img v-if="artwork" :src="artwork" alt="" loading="lazy" @error="artwork = null">
        <Music2 v-else :size="21" aria-hidden="true" />
      </div>
      <div :class="$style.body">
        <strong :class="$style.title" :title="track?.title ?? title">{{ track?.title ?? title }}</strong>
        <span v-if="metadata" :class="$style.metadata" :title="metadata">{{ metadata }}</span>
      </div>
    </div>
    <div :class="$style.source" :title="sourceDescription">
      <span v-if="source" :aria-hidden="sourceDescription ? 'true' : undefined">{{ source }}</span>
      <span v-else aria-hidden="true">—</span>
      <span v-if="sourceDescription" :class="$style['visually-hidden']">{{ sourceDescription }}</span>
      <span v-if="sourceDetail" :class="$style['source-detail']" :aria-hidden="sourceDescription ? 'true' : undefined">{{ sourceDetail }}</span>
    </div>
    <div :class="$style.state">
      <div :class="$style.badge">
        <Check v-if="tone === 'ready'" :size="19" aria-hidden="true" />
        <CircleAlert v-else-if="tone === 'error'" :size="19" aria-hidden="true" />
        <span v-else :class="$style.dot" aria-hidden="true" />
        <span>{{ status }}</span>
      </div>
      <div v-if="$slots.default" :class="$style.details">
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
  grid-template-columns: minmax(0, 35%) minmax(0, 21%) minmax(0, 1fr) max-content;
  align-items: center;
  gap: var(--space-xs) var(--space-sm);
  min-inline-size: 0;
  min-block-size: 4.5rem;
  padding: 0.625rem var(--space-xs);
  border: var(--border-width) solid transparent;
  border-radius: var(--ag-row-radius, var(--radius-control));
}

.row:hover, .row:focus-within, .selected {
  background: var(--ag-row-hover, var(--color-hover));
}

.active {
  border-color: var(--glass-border);
  background: var(--ag-row-active, var(--color-elevated));
}

.identity {
  display: flex;
  align-items: center;
  gap: 0.875rem;
  min-inline-size: 0;
}

.cover {
  display: grid;
  flex: none;
  place-items: center;
  inline-size: 3.125rem;
  aspect-ratio: 1;
  overflow: hidden;
  border-radius: 0.625rem;
  background: var(--ag-control-fill, var(--color-field));
  color: var(--color-iris, var(--color-text-secondary));
}

.cover img {
  inline-size: 100%;
  block-size: 100%;
  object-fit: cover;
}

.body {
  display: grid;
  gap: 0.0625rem;
  min-inline-size: 0;
}

.title, .metadata {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.title {
  @include type.text-style(track-title);
  @include type.text-weight(extra-bold);
}

.metadata, .source {
  color: var(--color-text-secondary);

  @include type.text-style(body);
}

.source, .state {
  display: grid;
  min-inline-size: 0;
  align-content: center;
  gap: var(--space-xs);
  overflow-wrap: anywhere;
}

.source-detail, .details {
  color: var(--color-text-muted);

  @include type.text-style(compact);
  @include type.text-tabular;
}

.details {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--space-xs) var(--space-sm);
}

.badge {
  display: flex;
  align-items: center;
  gap: var(--space-sm);
  color: var(--color-text-secondary);

  @include type.text-style(body);
  @include type.text-weight(bold);
}

.badge svg {
  flex: none;
}

.dot {
  flex: none;
  inline-size: 0.5rem;
  block-size: 0.5rem;
  margin-inline: 0.3rem;
  border-radius: var(--radius-pill);
  background: currentcolor;
}

.ready .badge, .active .badge {
  color: var(--color-accent);
}

.active .dot {
  box-shadow: 0 0 0 0.35rem color-mix(in srgb, currentcolor 18%, transparent);
}

.error .badge {
  color: var(--color-error);
}

.actions {
  display: flex;
  flex-wrap: nowrap;
  align-items: center;
  justify-content: flex-end;
  gap: var(--space-xs);
}

.visually-hidden {
  position: absolute;
  inline-size: 1px;
  block-size: 1px;
  overflow: hidden;
  clip-path: inset(50%);
  white-space: nowrap;
}

@container (max-width: 39rem) {
  .row {
    grid-template-columns: minmax(0, 1fr) auto;
    gap: var(--space-sm);
    padding-inline: var(--space-sm);
  }

  .identity {
    grid-column: 1 / -1;
  }

  .source, .state {
    grid-column: 1;
    margin-inline-start: 4rem;
  }

  .actions {
    grid-column: 2;
    grid-row: 2 / span 2;
    align-self: start;
  }

  .title, .metadata {
    white-space: normal;
    overflow-wrap: anywhere;
  }
}
</style>
