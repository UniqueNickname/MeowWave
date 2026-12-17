<script setup lang="ts">
import { Music2 } from '@lucide/vue'
import { onScopeDispose, ref, watch } from 'vue'
import { loadedArtworkColor } from '../artwork-color'

const props = defineProps<{ artwork?: string | null; shape?: 'square' | 'circle'; label?: string; subtitle?: string; featured?: boolean; banner?: boolean; collage?: boolean; fallbackGradient?: boolean; tintFromArtwork?: boolean }>()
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
    :class="[$style.header, { [$style.featured]: featured, [$style.banner]: featured && banner, [$style.collage]: featured && collage, [$style.tinted]: Boolean(bannerRgb) }]"
    :style="bannerRgb ? { '--artist-banner-rgb': bannerRgb } : undefined"
  >
    <img
      v-if="featured && artwork && !failed" :key="tintFromArtwork ? artwork : undefined" ref="backgroundImage" :class="$style.background" :src="artwork" alt="" aria-hidden="true"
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
        {{ subtitle }}
      </p>
      <p v-if="$slots.details" :class="$style.subtitle">
        <slot name="details" />
      </p>
    </div>
  </header>
</template>

<style module lang="scss">
@use '../styles/typography' as type;

.header {
  display: flex;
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
  background: linear-gradient(115deg, #253b42, #131b21);
}

.banner .background {
  inset: 0 0 0 auto;
  inline-size: 72%;
  block-size: 100%;
  object-position: center 35%;
  filter: none;
  mask-image: linear-gradient(to right, transparent 0%, rgb(0 0 0 / 12%) 12%, rgb(0 0 0 / 55%) 33%, #000 60%);
}

.featured.banner::after {
  background: linear-gradient(90deg, rgb(21 37 44 / 75%) 0%, rgb(21 37 44 / 45%) 32%, transparent 76%),
    linear-gradient(0deg, rgb(12 17 21 / 70%), transparent 75%);
}

.featured.banner.tinted {
  background: linear-gradient(115deg, rgb(var(--artist-banner-rgb)), #131b21);
}

.banner.tinted .background {
  // Cap even white artwork at sRGB 107 for contrast against the near-white metadata.
  filter: brightness(0.42);
}

.featured.banner.tinted::after {
  background: linear-gradient(90deg, rgb(var(--artist-banner-rgb) / 75%) 0%, rgb(var(--artist-banner-rgb) / 45%) 32%, transparent 76%),
    linear-gradient(0deg, rgb(12 17 21 / 70%), transparent 75%);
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

@media (width <= 520px) {
  .header.featured:not(.banner) {
    align-items: flex-start;
    flex-direction: column;
  }
}
</style>
