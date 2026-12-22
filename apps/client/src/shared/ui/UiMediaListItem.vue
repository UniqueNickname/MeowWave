<script setup lang="ts">
import { Disc3 } from '@lucide/vue'
import { ref, watch } from 'vue'

const props = defineProps<{ title: string; subtitle?: string; artwork?: string | null; active?: boolean; compact?: boolean; circle?: boolean; fallbackGradient?: boolean; fallbackTone?: 'favorite' }>()
defineEmits<{ open: [] }>()
const failed = ref(false)
watch(() => props.artwork, () => { failed.value = false })
</script>

<template>
  <button
    type="button" :class="[$style.item, { [$style.active]: active, [$style.compact]: compact }]"
    :aria-current="active ? 'true' : undefined" :aria-label="compact ? title : undefined" :title="title" @click="$emit('open')"
  >
    <span :class="[$style.artwork, { [$style.circle]: circle, [$style.gradient]: fallbackGradient && (!artwork || failed), [$style.favorite]: fallbackTone === 'favorite' && (!artwork || failed) }]" aria-hidden="true">
      <img v-if="artwork && !failed" :src="artwork" alt="" loading="lazy" @error="failed = true">
      <slot v-else name="fallback">
        <Disc3 :size="18" />
      </slot>
    </span>
    <span v-if="!compact" :class="$style.info">
      <strong>{{ title }}</strong>
      <span v-if="subtitle">{{ subtitle }}</span>
    </span>
  </button>
</template>

<style module lang="scss">
@use '../styles/typography' as type;

.item {
  display: flex;
  align-items: center;
  gap: var(--ag-library-gap, var(--space-md));
  position: relative;
  inline-size: 100%;
  min-inline-size: 0;
  padding: var(--ag-library-row-padding, var(--space-xs)) var(--ag-library-inline-padding, var(--space-sm));
  border: 1px solid transparent;
  border-radius: var(--radius-artwork);
  background: transparent;
  color: var(--color-text-primary);

  @include type.text-inherit;
  @include type.text-align-start;

  cursor: pointer;
}

.item:hover {
  background: var(--color-hover);
}

.item.active {
  background: color-mix(in srgb, var(--color-selected) 78%, transparent);
  border-color: var(--glass-border);
}

.item.active:not(.compact)::before {
  content: '';
  position: absolute;
  inset-inline-start: 0;
  inset-block: 25%;
  inline-size: 3px;
  border-radius: var(--radius-pill);
  background: var(--color-accent);
}

.artwork {
  display: grid;
  flex: none;
  place-items: center;
  inline-size: var(--ag-library-artwork, 2.5rem);
  aspect-ratio: 1;
  overflow: hidden;
  border-radius: var(--library-item-artwork-radius, calc(var(--radius-artwork) * 0.65));
  background: var(--color-field);
}

.compact {
  inline-size: var(--ag-library-artwork, 2.5rem);
  padding: 0;
  border: 0;
}

.compact.active {
  box-shadow: inset 0 0 0 1px var(--glass-border);
}

.artwork.gradient {
  background: var(--fill-accent);
  color: var(--color-on-accent);
}

.artwork.favorite {
  background: var(--fill-favorite);
  color: var(--color-text-primary);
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
  flex: 1;
  min-inline-size: 0;
}

.info strong, .info span {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.info strong {
  @include type.text-style(body);
  @include type.text-weight(semibold);
}

.info span {
  color: var(--color-text-secondary);

  @include type.text-style(compact);
}

:global([data-radio-last-station]) .info strong {
  @include type.text-style(section);
  @include type.text-weight(bold);
}

:global([data-radio-last-station]) .info span {
  @include type.text-style(body);
}
</style>
