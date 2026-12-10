<script setup lang="ts">
import { Music2, Play } from '@lucide/vue'
import { ref, watch } from 'vue'

const props = defineProps<{
  title: string
  subtitle?: string
  artwork?: string | null
  duration?: string
  playLabel?: string
  disabled?: boolean
  active?: boolean
}>()
defineEmits<{ play: [] }>()
const failed = ref(false)
watch(() => props.artwork, () => { failed.value = false })
</script>

<template>
  <div :class="[$style.row, { [$style.active]: active }]" :aria-current="active ? 'true' : undefined">
    <component
      :is="playLabel ? 'button' : 'span'"
      :type="playLabel ? 'button' : undefined"
      :disabled="playLabel ? disabled : undefined"
      :aria-label="playLabel"
      :title="playLabel"
      :class="$style.artwork"
      @click="playLabel && $emit('play')"
    >
      <slot name="artwork">
        <img v-if="artwork && !failed" :src="artwork" alt="" loading="lazy" @error="failed = true">
        <Music2 v-else :size="18" aria-hidden="true" />
      </slot>
      <Play v-if="playLabel" :class="$style.play" :size="18" aria-hidden="true" />
    </component>
    <div :class="$style.details">
      <strong :title="title"><slot name="title">{{ title }}</slot></strong>
      <div :class="$style.subtitle">
        <slot name="subtitle">{{ subtitle }}</slot>
      </div>
      <slot name="details" />
    </div>
    <span v-if="duration" :class="$style.duration">{{ duration }}</span>
    <div v-if="$slots.actions" :class="$style.actions">
      <slot name="actions" />
    </div>
    <div v-if="$slots.feedback" :class="$style.feedback">
      <slot name="feedback" />
    </div>
  </div>
</template>

<style module lang="scss">
.row {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--space-sm);
  min-inline-size: 0;
  padding: var(--space-xs) var(--space-sm);
  border-radius: var(--radius-control);
}

.row:hover, .row:focus-within {
  background: var(--color-hover);
}

.row.active {
  background: var(--color-selected);
}

.row.active strong {
  color: var(--color-accent);
}

.artwork {
  position: relative;
  display: grid;
  flex: none;
  place-items: center;
  inline-size: 2.75rem;
  block-size: 2.75rem;
  overflow: hidden;
  padding: 0;
  border: 0;
  border-radius: var(--radius-control);
  background: var(--color-field);
  color: var(--color-text-muted);
}

button.artwork {
  cursor: pointer;
}

.artwork img {
  inline-size: 100%;
  block-size: 100%;
  object-fit: cover;
}

.play {
  position: absolute;
  inset: 0;
  inline-size: 100%;
  block-size: 100%;
  padding: 0.75rem;
  background: var(--color-media-overlay, rgb(0 0 0 / 55%));
  color: var(--color-media-overlay-ink, #fff);
  opacity: 0;
}

.row:hover .play, .artwork:focus-visible .play {
  opacity: 1;
}

@media (hover: none) {
  .play {
    opacity: 1;
  }
}

.details {
  display: grid;
  flex: 1 1 6rem;
  min-inline-size: 0;
}

.details strong, .subtitle {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.details strong {
  font-size: 0.875rem;
}

.subtitle, .duration, .feedback {
  color: var(--color-text-secondary);
  font-size: 0.75rem;
}

.duration {
  font-variant-numeric: tabular-nums;
}

.actions {
  display: flex;
  align-items: center;
  gap: var(--space-xs);
}

.feedback {
  flex-basis: 100%;
}
</style>
