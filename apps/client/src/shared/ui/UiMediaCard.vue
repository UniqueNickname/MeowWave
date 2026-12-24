<script setup lang="ts">
import { Disc3, Play, UserRound } from '@lucide/vue'
import { ref, watch } from 'vue'

const props = withDefaults(defineProps<{
  title: string
  subtitle?: string
  multilineSubtitle?: boolean
  artwork?: string | null
  artworkLoading?: boolean
  shape?: 'square' | 'circle'
  interactive?: boolean
  disabled?: boolean
  playLabel?: string
  pressed?: boolean
  fallbackGradient?: boolean; fallbackTone?: 'favorite'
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
      <span :class="[$style.artwork, { [$style['artwork-loading']]: artworkLoading, [$style.gradient]: fallbackGradient && (!artwork || failed), [$style.favorite]: fallbackTone === 'favorite' && (!artwork || failed) }]" aria-hidden="true">
        <img v-if="artwork && !failed" :src="artwork" alt="" loading="lazy" @error="failed = true">
        <slot v-else name="fallback">
          <UserRound v-if="shape === 'circle'" :size="40" />
          <Disc3 v-else :size="40" />
        </slot>
      </span>
      <strong :title="title"><slot name="title">{{ title }}</slot></strong>
      <span v-if="subtitle || $slots.subtitle" :class="[$style.subtitle, { [$style.multiline]: multilineSubtitle }]" :title="subtitle">
        <slot name="subtitle">{{ subtitle }}</slot>
      </span>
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
  container-type: inline-size;
  min-inline-size: 0;
  padding: var(--media-card-padding, var(--ag-card-padding, var(--space-xs)));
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
  gap: var(--ag-card-gap, var(--media-card-vertical-gap, var(--space-xs)));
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
  display: grid;
  place-items: center;
  inline-size: 100%;
  aspect-ratio: 1;
  overflow: hidden;
  border-radius: var(--radius-artwork);
  background: var(--color-field);
  color: var(--color-text-muted);
}

.artwork-loading {
  background: transparent;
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

.artwork.favorite {
  background: var(--fill-favorite);
  color: var(--color-text-primary);
}

.circle .artwork {
  border-radius: 50%;
}

.circle .content {
  @include type.text-align-center;
}

:global([data-radio-stations]) .circle .content {
  @include type.text-align-start;
}

.content strong, .subtitle {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.content strong {
  margin-block-start: var(--ag-card-title-offset, 0);

  @include type.text-item-title;
}

.subtitle {
  color: var(--color-text-secondary);

  @include type.text-style(compact);
}

.subtitle.multiline {
  display: -webkit-box;
  -webkit-box-orient: vertical;
  -webkit-line-clamp: 2;
  white-space: normal;
  overflow-wrap: anywhere;
}

.play {
  position: absolute;
  inset-inline-end: var(--ag-card-play-inset, var(--space-sm));
  inset-block-start: var(--space-sm);
  inset-block-start: var(--ag-card-play-top, calc(100cqi - 2.5rem));
  display: grid;
  place-items: center;
  inline-size: var(--ag-card-play-size, 2.25rem);
  block-size: var(--ag-card-play-size, 2.25rem);
  border: 0;
  border-radius: 50%;
  background: var(--color-elevated);
  color: var(--color-text-primary);
  cursor: pointer;
}

.play svg {
  fill: var(--ag-card-play-fill, none);
}
</style>
