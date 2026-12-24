<script setup lang="ts">
withDefaults(defineProps<{ shape?: 'square' | 'circle' | 'line'; fillArtwork?: boolean }>(), { shape: 'line' })
</script>

<template>
  <span aria-hidden="true" :data-artwork-skeleton="fillArtwork || undefined" :class="[$style.skeleton, $style[shape], { [$style.fill]: fillArtwork }]" />
</template>

<style module lang="scss">
.skeleton {
  display: block;
  inline-size: 100%;
  border-radius: var(--radius-control);
  background: var(--color-field);
  animation: pulse 1.5s ease-in-out infinite alternate;
}

@supports (background: color-mix(in srgb, currentcolor, transparent)) {
  .skeleton {
    background: color-mix(in srgb, var(--color-text-muted) 33%, var(--color-field));
  }
}

.line {
  block-size: 1rem;
}

.square, .circle {
  aspect-ratio: 1;
}

.square {
  border-radius: var(--radius-artwork, var(--radius-control));
}

.circle {
  border-radius: 50%;
}

.fill {
  inline-size: 100%;
  block-size: 100%;
  aspect-ratio: auto;
  border-radius: inherit;
}

@keyframes pulse {
  from {
    opacity: 0.55;
  }

  to {
    opacity: 1;
  }
}

@media (prefers-reduced-motion: reduce) {
  .skeleton {
    animation: none;
  }
}
</style>
