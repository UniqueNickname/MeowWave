<script setup lang="ts">
import { ChevronDown } from '@lucide/vue'

defineProps<{ label: string; open?: boolean; compact?: boolean }>()
</script>

<template>
  <details :class="[$style.root, { [$style.compact]: compact }]" :open="open">
    <summary :class="$style.trigger">
      <span>{{ label }}</span>
      <ChevronDown :size="16" aria-hidden="true" :class="$style.chevron" />
    </summary>
    <div :class="$style.content">
      <slot />
    </div>
  </details>
</template>

<style module lang="scss">
@use '../styles/typography' as type;

.root {
  min-inline-size: 0;
  border: var(--border-width) solid var(--color-border);
  border-radius: var(--radius-control);
  background: var(--color-surface);
}

.trigger {
  @include type.text-weight(semibold);

  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--space-sm);
  min-block-size: var(--control-size);
  padding: var(--space-xs) var(--space-sm);
  border-radius: inherit;
  color: var(--color-text-primary);
  overflow-wrap: anywhere;
  cursor: pointer;
  list-style: none;
}

.trigger::-webkit-details-marker {
  display: none;
}

.trigger:hover {
  background: var(--color-hover);
}

.trigger:focus-visible {
  outline: 2px solid var(--color-focus);
  outline-offset: -2px;
}

.compact .trigger {
  @include type.text-style(secondary);

  min-block-size: var(--control-size-compact, 2.25rem);
}

.chevron {
  flex: none;
  color: var(--color-text-secondary);
}

.root[open] > .trigger {
  border-end-start-radius: 0;
  border-end-end-radius: 0;
  background: var(--color-hover);
}

.root[open] > .trigger .chevron {
  transform: rotate(180deg);
}

.content {
  display: grid;
  gap: var(--space-sm);
  min-inline-size: 0;
  padding: var(--space-sm);
  border-block-start: var(--border-width) solid var(--color-border);
}

@media (pointer: coarse) {
  .compact .trigger {
    min-block-size: var(--control-size);
  }
}
</style>
