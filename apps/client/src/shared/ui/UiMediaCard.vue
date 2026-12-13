<script setup lang="ts">
import { Check, Disc3, Play, UserRound } from '@lucide/vue'
import { ref, watch } from 'vue'

const props = withDefaults(defineProps<{
  title: string
  subtitle?: string
  artwork?: string | null
  shape?: 'square' | 'circle'
  interactive?: boolean
  disabled?: boolean
  playLabel?: string
  pressed?: boolean
  fallbackGradient?: boolean
  downloadStatus?: { state: 'complete' | 'partial'; label: string }
}>(), { shape: 'square', interactive: true, pressed: undefined })
defineEmits<{ open: []; play: [] }>()
const failed = ref(false)
watch(() => props.artwork, () => { failed.value = false })
</script>

<template>
  <div :class="[$style.card, $style[shape], { [$style.selected]: pressed }]">
    <component
      :is="interactive ? 'button' : 'div'"
      :type="interactive ? 'button' : undefined"
      :disabled="interactive ? disabled : undefined"
      :aria-pressed="interactive ? pressed : undefined"
      :class="$style.content"
      @click="interactive && $emit('open')"
    >
      <span :class="[$style.artwork, { [$style.gradient]: fallbackGradient && (!artwork || failed) }]">
        <img v-if="artwork && !failed" :src="artwork" alt="" loading="lazy" @error="failed = true">
        <slot v-else name="fallback">
          <UserRound v-if="shape === 'circle'" :size="40" aria-hidden="true" />
          <Disc3 v-else :size="40" aria-hidden="true" />
        </slot>
        <span v-if="downloadStatus" :class="[$style['download-status'], $style[downloadStatus.state]]" :data-release-download-status="downloadStatus.state" role="img" :aria-label="downloadStatus.label" :title="downloadStatus.label">
          <Check :size="16" aria-hidden="true" />
        </span>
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
@use '../styles/typography' as type;

.card {
  position: relative;
  min-inline-size: 0;
  padding: var(--space-xs);
  border-radius: var(--radius-control);
}

.card:hover, .card:focus-within {
  background: var(--color-hover);
}

.card.selected {
  outline: 2px solid var(--color-accent);
  outline-offset: -2px;
}

.content {
  display: grid;
  gap: var(--space-xs);
  inline-size: 100%;
  padding: 0;
  border: 0;
  background: transparent;
  color: inherit;

  @include type.text-inherit;
  @include type.text-align-start;
}

button.content {
  cursor: pointer;
}

button.content:disabled {
  cursor: default;
  opacity: 0.65;
}

.artwork {
  position: relative;
  display: grid;
  place-items: center;
  inline-size: 100%;
  aspect-ratio: 1;
  overflow: hidden;
  border-radius: var(--radius-control);
  background: var(--color-field);
  color: var(--color-text-muted);
}

.download-status {
  position: absolute;
  inset-block-end: var(--space-sm);
  inset-inline-end: var(--space-sm);
  display: grid;
  place-items: center;
  inline-size: 1.5rem;
  block-size: 1.5rem;
  border-radius: 50%;
  background: var(--color-download-indicator-background);
}

.complete {
  color: var(--color-download-complete);
}

.partial {
  color: var(--color-download-partial);
}

.gradient {
  background: var(--fill-accent);
  color: var(--color-on-accent);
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
  @include type.text-align-center;
}

.content strong, .subtitle {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.content strong {
  @include type.text-style(secondary);
  @include type.text-weight(semibold);
}

.subtitle {
  color: var(--color-text-secondary);

  @include type.text-style(compact);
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
