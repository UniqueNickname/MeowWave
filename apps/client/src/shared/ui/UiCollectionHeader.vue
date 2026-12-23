<script setup lang="ts">
import { Music2 } from '@lucide/vue'
import { onScopeDispose, ref, watch } from 'vue'
import { loadedArtworkColor } from '../artwork-color'

const props = defineProps<{ artwork?: string | null; shape?: 'square' | 'circle'; label?: string; subtitle?: string; featured?: boolean; banner?: boolean; collage?: boolean; fallbackGradient?: boolean; tintFromArtwork?: boolean; variant?: 'ambient' | 'compact' | 'recommendation' }>()
const failed = ref(false)
const bannerRgb = ref<string>()
const backgroundImage = ref<HTMLImageElement>()
let generation = 0
watch(() => [props.artwork, props.featured, props.banner, props.tintFromArtwork], () => {
  failed.value = false
  bannerRgb.value = undefined
  generation++
}, { flush: 'sync' })
onScopeDispose(() => { generation++ })

async function readBannerColor(image: HTMLImageElement) {
  const artwork = props.artwork
  if (!props.featured || !props.banner || !props.tintFromArtwork || !artwork || image.getAttribute('src') !== artwork) return
  const current = generation
  const color = await loadedArtworkColor(image, artwork)
  if (!color || generation !== current || failed.value) return
  // Cap the background independently from the measured artwork color.
  const scale = Math.min(1, 98 / Math.max(1, ...color))
  bannerRgb.value = color.map(channel => Math.round(channel * scale)).join(' ')
}

watch(backgroundImage, (image) => {
  if (image?.complete && image.naturalWidth) void readBannerColor(image)
}, { flush: 'post' })
</script>

<template>
  <header
    data-collection-header
    :class="[$style.header, { [$style.featured]: featured, [$style.banner]: featured && banner, [$style.collage]: featured && collage, [$style.ambient]: variant === 'ambient', [$style.compact]: variant === 'compact', [$style.recommendation]: variant === 'recommendation' }]"
    :style="bannerRgb ? { '--artist-banner-rgb': bannerRgb } : undefined"
  >
    <img
      v-if="featured && artwork && !failed && !variant" :key="tintFromArtwork ? artwork : undefined" ref="backgroundImage" :class="$style.background" :src="artwork" alt="" aria-hidden="true"
      @load="event => readBannerColor(event.currentTarget as HTMLImageElement)" @error="failed = true"
    >
    <div v-if="featured && !banner" :class="[$style.artwork, { [$style.circle]: shape === 'circle', [$style.gradient]: fallbackGradient && (!artwork || failed) }]" aria-hidden="true">
      <img v-if="artwork && !failed" :src="artwork" alt="" @error="failed = true">
      <slot v-else name="fallback">
        <Music2 :size="48" />
      </slot>
    </div>
    <div :class="$style.info">
      <span v-if="label" :class="$style.label">{{ label }}</span>
      <slot />
      <p v-if="subtitle" :class="$style.subtitle">
        <span v-if="variant === 'compact' && label" :class="$style['compact-label']">{{ label }} · </span>{{ subtitle }}
      </p>
      <p v-if="$slots.details" :class="$style.subtitle">
        <slot name="details" />
      </p>
      <div v-if="$slots['collection-actions']" :class="$style['inline-actions']">
        <slot name="collection-actions" />
      </div>
    </div>
    <div v-if="$slots.actions" :class="$style.actions">
      <slot name="actions" />
    </div>
  </header>
</template>

<style module lang="scss">
@use '../styles/typography' as type;

.header {
  display: flex;
  flex-shrink: 0;
  align-items: flex-end;
  gap: var(--space-md);
  padding: var(--space-md);
  background: var(--fill-workspace-header) var(--workspace-surface, var(--color-surface));
  border-block-end: var(--panel-divider-width) solid var(--color-panel-border);
}

.header.featured {
  position: relative;
  isolation: isolate;
  overflow: hidden;
  min-block-size: clamp(12rem, 24vw, 19rem);
  gap: clamp(1rem, 3vw, 2rem);
  padding: clamp(1rem, 3vw, 2rem);
  border-radius: var(--workspace-panel-radius, var(--radius-panel)) var(--workspace-panel-radius, var(--radius-panel)) 0 0;
  background: var(--color-surface);
  color: #fff;
}

.featured.collage {
  background: linear-gradient(115deg, #253b42, #131b21);
}

.featured::after {
  position: absolute;
  z-index: -1;
  inset: 0;
  background: linear-gradient(0deg, rgb(12 17 21 / 95%), rgb(12 17 21 / 25%));
  content: '';
}

.background {
  position: absolute;
  z-index: -2;
  inset: -2rem;
  inline-size: calc(100% + 4rem);
  block-size: calc(100% + 4rem);
  object-fit: cover;
  filter: blur(28px) brightness(0.75);
}

.featured.banner {
  min-block-size: clamp(16rem, 28vw, 23rem);
  background: linear-gradient(115deg, rgb(var(--artist-banner-rgb, 37 59 66)), #131b21);
}

.banner .background {
  inset: 50% auto auto 50%;
  inline-size: auto;
  max-inline-size: 100%;
  block-size: 118%;
  aspect-ratio: 1;
  object-fit: contain;
  filter: brightness(0.66);

  // Hide both square edges over the tinted backdrop rather than stretching the artwork.
  mask-image: linear-gradient(to right, transparent, rgb(0 0 0 / 25%) 9%, #000 24% 76%, rgb(0 0 0 / 25%) 91%, transparent);
  transform: translate(-50%, -50%);
}

.featured.banner::after {
  // On narrow windows the title can overlap the portrait.
  background: linear-gradient(0deg, rgb(12 17 21 / 78%), rgb(12 17 21 / 38%) 45%, transparent 84%);
}

.artwork {
  display: grid;
  flex: none;
  place-items: center;
  inline-size: clamp(6rem, 19vw, 14rem);
  aspect-ratio: 1;
  overflow: hidden;
  border-radius: var(--radius-control);
  background: var(--color-field);
  color: var(--color-accent);
  box-shadow: var(--panel-shadow);
}

.artwork.gradient {
  background: var(--fill-accent);
  color: var(--color-on-accent);
}

.artwork.circle {
  border-radius: 50%;
}

.artwork img {
  inline-size: 100%;
  block-size: 100%;
  object-fit: cover;
}

.info {
  display: grid;
  min-inline-size: 0;
  gap: var(--space-xs);
  overflow-wrap: anywhere;
}

.label, .subtitle {
  color: var(--color-text-secondary);

  @include type.text-style(secondary);
}

.subtitle {
  margin: 0;
}

.info h1 {
  margin: 0;

  @include type.text-heading(section);
}

.featured h1 {
  @include type.text-collection-title;
}

.featured .label, .featured .subtitle {
  color: rgb(255 255 255 / 90%);
}

.header.ambient.featured, .header.compact.featured {
  overflow: visible;
  z-index: 1;
  min-block-size: 0;
  gap: var(--space-lg);
  padding: var(--space-md);
  align-items: center;
  background: transparent;
}

.header.ambient.featured::after, .header.compact.featured::after {
  display: none;
}

.ambient.featured .info {
  gap: var(--space-sm);
}

.ambient .inline-actions {
  margin-block-start: var(--space-xs);
}

.ambient .inline-actions :global([data-ui-icon-button]) {
  border-color: var(--glass-border);
  border-radius: var(--radius-pill);
  background: var(--color-field);
  color: var(--color-text-primary);
}

.ambient .inline-actions :global([data-ui-icon-button]:hover:enabled) {
  background: var(--color-hover);
  color: var(--color-accent);
}

.ambient.featured .artwork {
  inline-size: clamp(6rem, 13vw, 11rem);
  border-radius: var(--radius-artwork);
}

.header.compact.featured {
  flex-wrap: wrap;
  border: var(--border-width) solid var(--glass-border);
  border-radius: var(--radius-panel);
  background: var(--glass-fill);
}

.compact.featured .artwork {
  inline-size: 5.25rem;
  border-radius: var(--radius-artwork);
}

.compact.featured .artwork img {
  object-fit: contain;
}

.compact.featured h1 {
  @include type.text-style(title);
  @include type.text-weight(extra-bold);
}

.compact .info {
  flex: 1;
}

.actions {
  margin-inline-start: auto;
  min-inline-size: 0;
}

.actions :deep([data-collection-actions]) {
  padding: 0;
}

@media (width <= 520px) {
  .header.featured:not(.banner, .compact) {
    align-items: flex-start;
    flex-direction: column;
  }
}

.compact-label {
  display: none;
}

@media (width > 46rem) {
  :global(:root[data-ambient-desktop]) .header.compact.featured {
    min-block-size: 108px;
    padding: 11px 25px 11px 13px;
    gap: 22px;
    background: var(--ag-artist-fill);
  }

  :global(:root[data-ambient-desktop]) .compact.featured .artwork {
    border-radius: 50%;
  }

  :global(:root[data-ambient-desktop]) .compact.featured .artwork img {
    object-fit: cover;
  }

  :global(:root[data-ambient-desktop]) .compact.featured .info {
    gap: 8px;
  }

  :global(:root[data-ambient-desktop]) .compact.featured .info:has(.subtitle) .label {
    display: none;
  }

  :global(:root[data-ambient-desktop]) .compact.featured .compact-label {
    display: inline;
  }

  :global(:root[data-ambient-desktop]) .compact.featured .subtitle {
    @include type.text-style(body);
  }

  :global(:root[data-ambient-desktop]) .compact.featured h1 {
    @include type.text-style(title);
    @include type.text-weight(extra-bold);
  }
}

@media (width > 77rem) {
  :global(:root[data-ambient-desktop]) .header.ambient.featured {
    min-block-size: 184px;
    gap: 28px;
    padding: 0 4px;
    border: 0;
  }

  :global(:root[data-ambient-desktop]) .ambient.featured .artwork {
    inline-size: 184px;
    padding: 5px;
    border: 1px solid var(--glass-border);
    transform: translateY(2px);
  }

  :global(:root[data-ambient-desktop]) .ambient.featured .artwork img {
    border-radius: var(--radius-artwork);
  }

  :global(:root[data-ambient-desktop]) .ambient.featured .info {
    align-self: start;
    gap: 0;
  }

  :global(:root[data-ambient-desktop]) .ambient.featured .label {
    @include type.text-style(lead);
    @include type.text-weight(bold);
  }

  :global(:root[data-ambient-desktop]) .ambient.featured h1 {
    margin-block-start: -4px;
  }

  :global(:root[data-ambient-desktop]) .ambient.featured .subtitle {
    margin-block-start: 11px;

    @include type.text-style(lead);
    @include type.text-weight(medium);
  }

  :global(:root[data-ambient-desktop]) .ambient.featured .inline-actions {
    margin-block-start: 21px;
  }
}

@media (width > 46rem) {
  :global(:root[data-ambient-desktop]) .header.recommendation.featured {
    min-block-size: 228px;
    gap: 32px;
    padding: 15px 23px 21px;
    align-items: center;
    border: 1px solid var(--glass-border);
    border-radius: var(--radius-panel);
    background: var(--ag-artist-fill);
  }

  :global(:root[data-ambient-desktop]) .recommendation.featured::after {
    display: none;
  }

  :global(:root[data-ambient-desktop]) .recommendation .artwork {
    inline-size: 312px;
    block-size: 184px;
    transform: translateY(3px);
    background: transparent;
    box-shadow: none;
    overflow: visible;
  }

  :global(:root[data-ambient-desktop]) .recommendation .info {
    flex: 1;
    align-self: start;
    gap: 0;
  }

  :global(:root[data-ambient-desktop]) .recommendation .label,
  :global(:root[data-ambient-desktop]) .recommendation .subtitle {
    @include type.text-style(lead);
  }

  :global(:root[data-ambient-desktop]) .recommendation .label {
    @include type.text-weight(bold);
  }

  :global(:root[data-ambient-desktop]) .recommendation h1 {
    margin-block-start: 3px;
  }

  :global(:root[data-ambient-desktop]) .recommendation .subtitle {
    margin-block-start: 9px;

    @include type.text-weight(medium);
  }

  :global(:root[data-ambient-desktop]) .recommendation .inline-actions {
    margin-block-start: 24px;
  }

  :global(:root[data-ambient-desktop]) .recommendation .inline-actions :global([data-collection-actions]) {
    gap: 12px;
  }

  :global(:root[data-ambient-desktop]) .recommendation .inline-actions :global([data-collection-actions]) > button:first-child {
    min-inline-size: 132px;
  }

  :global(:root[data-ambient-desktop]) .recommendation .inline-actions :global([data-recommendation-save]) {
    min-inline-size: 238px;
  }

  :global(:root[data-ambient-desktop]) .recommendation .actions:has(:global([id='radio-all-stations'])) {
    align-self: flex-end;
  }

  :global(:root[data-ambient-desktop]) .recommendation .inline-actions :global([data-ui-icon-button]) {
    border: 1px solid var(--glass-border);
    border-radius: 21px;
    background: var(--ag-control-fill);
    color: var(--color-text-primary);
  }
}

@media (46rem < width <= 77rem) {
  :global(:root[data-ambient-desktop]) .header.recommendation.featured {
    gap: var(--space-md);
    flex-wrap: wrap;
    min-block-size: 0;
  }

  :global(:root[data-ambient-desktop]) .recommendation .artwork {
    inline-size: 218px;
    block-size: 130px;
  }
}
</style>
