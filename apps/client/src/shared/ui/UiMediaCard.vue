<script setup lang="ts">
import { Disc3, Play, UserRound } from '@lucide/vue'
import { ref, watch } from 'vue'

const props = withDefaults(defineProps<{
  title: string
  subtitle?: string
  artwork?: string | null
  shape?: 'square' | 'circle'
  interactive?: boolean
  disabled?: boolean
  playLabel?: string
}>(), { shape: 'square', interactive: true })
defineEmits<{ open: []; play: [] }>()
const failed = ref(false)
watch(() => props.artwork, () => { failed.value = false })
</script>

<template>
  <div :class="[$style.card, $style[shape]]">
    <component
      :is="interactive ? 'button' : 'div'"
      :type="interactive ? 'button' : undefined"
      :disabled="interactive ? disabled : undefined"
      :class="$style.content"
      @click="interactive && $emit('open')"
    >
      <span :class="$style.artwork" aria-hidden="true">
        <img v-if="artwork && !failed" :src="artwork" alt="" loading="lazy" @error="failed = true">
        <slot v-else name="fallback">
          <UserRound v-if="shape === 'circle'" :size="40" />
          <Disc3 v-else :size="40" />
        </slot>
      </span>
      <strong :title="title">{{ title }}</strong>
      <span v-if="subtitle" :class="$style.subtitle" :title="subtitle">{{ subtitle }}</span>
    </component>
    <button v-if="playLabel" type="button" :class="$style.play" :aria-label="playLabel" :title="playLabel" :disabled="disabled" @click="$emit('play')">
      <Play :size="20" aria-hidden="true" />
    </button>
  </div>
</template>

<style module lang="scss">
.card {
  position: relative;
  min-inline-size: 0;
  padding: var(--space-xs);
  border-radius: var(--radius-control);
}

.card:hover, .card:focus-within {
  background: var(--color-hover);
}

.content {
  display: grid;
  gap: var(--space-xs);
  inline-size: 100%;
  padding: 0;
  border: 0;
  background: transparent;
  color: inherit;
  font: inherit;
  text-align: start;
}

button.content {
  cursor: pointer;
}

button.content:disabled {
  cursor: default;
  opacity: 0.65;
}

.artwork {
  display: grid;
  place-items: center;
  inline-size: 100%;
  aspect-ratio: 1;
  overflow: hidden;
  border-radius: var(--radius-control);
  background: var(--color-field);
  color: var(--color-text-muted);
}

.artwork img {
  inline-size: 100%;
  block-size: 100%;
  object-fit: cover;
}

.circle .artwork {
  border-radius: 50%;
}

.circle .content {
  text-align: center;
}

.content strong, .subtitle {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.content strong {
  font-size: 0.875rem;
  font-weight: 650;
}

.subtitle {
  color: var(--color-text-secondary);
  font-size: 0.75rem;
}

.play {
  position: absolute;
  inset-block-start: var(--space-sm);
  inset-inline-end: var(--space-sm);
  display: grid;
  place-items: center;
  inline-size: 2.75rem;
  block-size: 2.75rem;
  border: 0;
  border-radius: 50%;
  background: var(--fill-accent);
  color: var(--color-on-accent);
  cursor: pointer;
}
</style>
