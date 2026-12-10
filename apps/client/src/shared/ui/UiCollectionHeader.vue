<script setup lang="ts">
import { Music2 } from '@lucide/vue'
import { ref, watch } from 'vue'

const props = defineProps<{ artwork?: string | null; shape?: 'square' | 'circle'; label?: string; subtitle?: string; featured?: boolean }>()
const failed = ref(false)
watch(() => props.artwork, () => { failed.value = false })
</script>

<template>
  <header :class="[$style.header, { [$style.featured]: featured }]">
    <div v-if="featured" :class="[$style.artwork, { [$style.circle]: shape === 'circle' }]" aria-hidden="true">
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
  background: var(--fill-workspace-header) var(--color-surface);
  border-block-end: 1px solid var(--color-panel-border);
}

.header.featured {
  padding: clamp(1rem, 3vw, 2rem);
}

.artwork {
  display: grid;
  flex: none;
  place-items: center;
  inline-size: clamp(5rem, 14vw, 12rem);
  aspect-ratio: 1;
  overflow: hidden;
  border-radius: var(--radius-control);
  background: var(--color-field);
  color: var(--color-accent);
  box-shadow: var(--panel-shadow);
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
  font-size: 0.875rem;
}

.subtitle {
  margin: 0;
}

.info h1 {
  margin: 0;

  @include type.text-heading(section);
}

.featured h1 {
  font-size: clamp(1.5rem, 3.5vw, 3.5rem);
  line-height: 1.15;
}
</style>
