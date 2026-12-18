<script setup lang="ts">
withDefaults(defineProps<{ shape?: 'square' | 'circle' | 'line' }>(), { shape: 'line' })
</script>

<template>
  <span aria-hidden="true" :class="[$style.skeleton, $style[shape]]" />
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

.circle {
  border-radius: 50%;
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
