<script setup lang="ts">
import { ChevronLeft, ChevronRight } from '@lucide/vue'
import { nextTick, onBeforeUnmount, onMounted, onUpdated, ref } from 'vue'

withDefaults(defineProps<{
  title: string
  previousLabel: string
  nextLabel: string
  size?: 'album' | 'artist'
  loading?: boolean
}>(), { size: 'album' })
const viewport = ref<HTMLElement>()
const canPrevious = ref(false)
const canNext = ref(false)
let observer: ResizeObserver | undefined

function measure() {
  const element = viewport.value
  if (!element) return
  canPrevious.value = element.scrollLeft > 1
  canNext.value = element.scrollLeft + element.clientWidth < element.scrollWidth - 1
}

onMounted(() => {
  if (typeof ResizeObserver !== 'undefined' && viewport.value) {
    observer = new ResizeObserver(measure)
    observer.observe(viewport.value)
  }
  void nextTick(measure)
})
onUpdated(measure)
onBeforeUnmount(() => observer?.disconnect())

function scroll(direction: number) {
  const element = viewport.value
  if (element) element.scrollBy({ left: direction * element.clientWidth * 0.85, behavior: typeof window.matchMedia === 'function' && window.matchMedia('(prefers-reduced-motion: reduce)').matches ? 'instant' : 'smooth' })
}
</script>

<template>
  <section :class="$style.slider" :aria-label="title">
    <header :class="$style.header">
      <h2>{{ title }}</h2>
      <div :class="$style.controls">
        <div :class="$style['header-actions']">
          <slot name="header-actions" />
        </div>
        <button type="button" :aria-label="previousLabel" :title="previousLabel" :disabled="loading || !canPrevious" @click="scroll(-1)">
          <ChevronLeft :size="20" aria-hidden="true" />
        </button>
        <button type="button" :aria-label="nextLabel" :title="nextLabel" :disabled="loading || !canNext" @click="scroll(1)">
          <ChevronRight :size="20" aria-hidden="true" />
        </button>
      </div>
    </header>
    <div ref="viewport" :class="[$style.viewport, $style[size]]" :tabindex="loading ? -1 : 0" role="group" :aria-label="title" @scroll.passive="measure">
      <slot />
    </div>
  </section>
</template>

<style module lang="scss">
@use '../styles/typography' as type;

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
  margin-block-end: var(--ag-shelf-header-gap, var(--space-xs));
}

.header h2 {
  margin: 0;

  @include type.text-shelf-heading;
}

.controls {
  flex: 0 0 auto;
}

.header h2 {
  min-inline-size: 0;
  overflow-wrap: anywhere;
}

.header-actions {
  display: flex;
  align-items: center;
  flex: 0 0 auto;
}

.header-actions:empty {
  display: none;
}

.header-actions button {
  white-space: nowrap;

  @include type.text-style(compact);

  padding-inline: var(--space-xs);
}

.controls > button {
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

.controls > button:hover:enabled {
  background: var(--color-hover);
  color: var(--color-text-primary);
}

.controls > button:disabled {
  opacity: 0.35;
  cursor: default;
}

.viewport {
  display: grid;
  grid-auto-flow: column;
  grid-auto-columns: var(--media-card-width);
  gap: var(--media-card-gap);
  overflow-x: auto;
  overscroll-behavior-inline: contain;
  scroll-snap-type: x proximity;
  padding-block-end: var(--ag-shelf-viewport-padding, var(--space-xs));
  scrollbar-width: none;
}

.viewport.artist {
  grid-auto-columns: clamp(6.5rem, 8vw, 8rem);
}

.viewport > * {
  scroll-snap-align: start;
}
</style>
