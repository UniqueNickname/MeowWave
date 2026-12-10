<script setup lang="ts">
import { ChevronLeft, ChevronRight } from '@lucide/vue'
import { ref } from 'vue'

withDefaults(defineProps<{
  title: string
  previousLabel: string
  nextLabel: string
  size?: 'album' | 'artist'
}>(), { size: 'album' })
const viewport = ref<HTMLElement>()

function scroll(direction: number) {
  const element = viewport.value
  if (element) element.scrollBy({ left: direction * element.clientWidth * 0.85, behavior: 'smooth' })
}
</script>

<template>
  <section :class="$style.slider" :aria-label="title">
    <header :class="$style.header">
      <h2>{{ title }}</h2>
      <div :class="$style.controls">
        <slot name="header-actions" />
        <button type="button" :aria-label="previousLabel" :title="previousLabel" @click="scroll(-1)">
          <ChevronLeft :size="20" aria-hidden="true" />
        </button>
        <button type="button" :aria-label="nextLabel" :title="nextLabel" @click="scroll(1)">
          <ChevronRight :size="20" aria-hidden="true" />
        </button>
      </div>
    </header>
    <div ref="viewport" :class="[$style.viewport, $style[size]]" tabindex="0" role="group" :aria-label="title">
      <slot />
    </div>
  </section>
</template>

<style module lang="scss">
.slider {
  inline-size: 100%;
  min-inline-size: 0;
  margin-block-end: var(--space-lg);
}

.header, .controls {
  display: flex;
  align-items: center;
  gap: var(--space-xs);
}

.header {
  justify-content: space-between;
  margin-block-end: var(--space-xs);
}

.header h2 {
  margin: 0;
  font-size: 1.125rem;
}

.controls button {
  display: grid;
  place-items: center;
  inline-size: 2rem;
  block-size: 2rem;
  padding: 0;
  border: 0;
  border-radius: 50%;
  background: transparent;
  color: var(--color-text-secondary);
  cursor: pointer;
}

.controls button:hover {
  background: var(--color-hover);
  color: var(--color-text-primary);
}

.viewport {
  display: grid;
  grid-auto-flow: column;
  grid-auto-columns: clamp(8rem, 11vw, 10.5rem);
  gap: var(--space-sm);
  overflow-x: auto;
  overscroll-behavior-inline: contain;
  scroll-snap-type: x proximity;
  padding-block-end: var(--space-xs);
  scrollbar-width: thin;
}

.viewport.artist {
  grid-auto-columns: clamp(6.5rem, 8vw, 8rem);
}

.viewport > * {
  scroll-snap-align: start;
}
</style>
