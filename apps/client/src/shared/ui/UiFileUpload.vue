<!-- Adapted from Inspira UI File Upload / FileUploadGrid (MIT), unovue/inspira-ui.
     Copyright (c) 2024-2026 rahulv.dev. See public/third-party-licenses/inspira-ui.txt. -->
<script setup lang="ts">
import { CheckCircle, Upload } from '@lucide/vue'
import { ref } from 'vue'

defineProps<{
  title: string
  hint: string
  formats: string
  fileName?: string
  disabled?: boolean
  pickOnly?: boolean
  compact?: boolean
}>()
const emit = defineEmits<{ pick: []; files: [files: File[]] }>()
const dragging = ref(false)

function leave(event: DragEvent) {
  const target = event.currentTarget as HTMLElement
  if (!(event.relatedTarget instanceof Node) || !target.contains(event.relatedTarget))
    dragging.value = false
}

function drop(event: DragEvent) {
  dragging.value = false
  if (event.dataTransfer?.files.length)
    emit('files', Array.from(event.dataTransfer.files))
}
</script>

<template>
  <div
    :class="[$style.upload, { [$style.dragging]: dragging, [$style.compact]: compact }]"
    @dragover.prevent="dragging = !disabled && !pickOnly" @dragleave="leave" @drop.prevent.stop="!disabled && !pickOnly && drop($event)"
  >
    <button type="button" :class="$style.target" :disabled="disabled" @click="emit('pick')">
      <span :class="$style.grid" aria-hidden="true" />
      <span :class="$style.copy">
        <strong>{{ title }}</strong>
        <span>{{ hint }}</span>
      </span>
      <span v-if="!compact" :class="$style.stack" aria-hidden="true">
        <span :class="$style.outline" />
        <span :class="$style.tile">
          <Upload :size="28" />
        </span>
      </span>
      <span :class="$style.formats">{{ formats }}</span>
    </button>
    <div v-if="fileName" :class="$style.file" role="status">
      <CheckCircle :size="20" aria-hidden="true" />
      <span>{{ fileName }}</span>
    </div>
  </div>
</template>

<style module lang="scss">
@use '../styles/typography' as type;

.upload {
  position: relative;
  min-inline-size: 0;
  overflow: hidden;
  border: var(--border-width) dashed var(--color-border);
  border-radius: var(--radius-panel);
  background: var(--color-surface);
}

.upload.dragging, .upload:focus-within {
  border-color: var(--color-accent);
}

.target {
  position: relative;
  isolation: isolate;
  display: grid;
  justify-items: center;
  gap: var(--space-md);
  inline-size: 100%;
  padding: var(--space-lg);
  border: 0;
  background: transparent;
  color: var(--color-text-primary);
  cursor: pointer;

  @include type.text-style(body);
  @include type.text-align-center;
}

.compact .target {
  gap: var(--space-sm);
  padding: var(--space-md);
}

.target:disabled {
  cursor: default;
  opacity: 0.6;
}

.grid {
  position: absolute;
  z-index: -1;
  inset: 0;
  background-image: linear-gradient(var(--color-panel-border) 1px, transparent 1px), linear-gradient(90deg, var(--color-panel-border) 1px, transparent 1px);
  background-size: 2rem 2rem;
  mask-image: radial-gradient(ellipse at center, black, transparent 75%);
  opacity: 0.55;
  pointer-events: none;
}

.copy {
  display: grid;
  gap: var(--space-xs);
}

.copy strong {
  @include type.text-style(section);
  @include type.text-weight(bold);
}

.copy > span, .formats {
  color: var(--color-text-secondary);

  @include type.text-style(secondary);
}

.stack {
  position: relative;
  display: grid;
  place-items: center;
  inline-size: 8rem;
  block-size: 8rem;
}

.tile, .outline {
  grid-area: 1 / 1;
  inline-size: 6rem;
  aspect-ratio: 1;
  border-radius: var(--radius-control);
}

.outline {
  border: var(--border-width) dashed var(--color-accent);
  opacity: 0;
  transition: opacity 180ms ease;
}

.tile {
  display: grid;
  place-items: center;
  border: var(--border-width) solid var(--color-panel-border);
  background: var(--color-elevated);
  color: var(--color-accent);
  box-shadow: var(--panel-shadow);
  transition: transform 220ms ease, box-shadow 220ms ease;
}

.target:hover:enabled .tile, .target:focus-visible .tile, .dragging .tile {
  transform: translate(0.75rem, -0.75rem);
}

.target:hover:enabled .outline, .target:focus-visible .outline, .dragging .outline {
  opacity: 1;
}

.file {
  display: flex;
  align-items: center;
  gap: var(--space-sm);
  margin: 0 var(--space-md) var(--space-md);
  padding: var(--space-sm);
  border: var(--border-width) solid var(--color-panel-border);
  border-radius: var(--radius-control);
  background: var(--color-field);
  color: var(--color-text-primary);
  overflow-wrap: anywhere;
}

.file svg {
  flex: none;
  color: var(--color-accent);
}

@media (prefers-reduced-motion: reduce) {
  .tile, .outline {
    transition: none;
  }
}
</style>
