<script setup lang="ts">
withDefaults(defineProps<{
  label: string
  pressed?: boolean
  disabled?: boolean
  busy?: boolean
  variant?: 'ghost' | 'primary'
  compact?: boolean
}>(), { pressed: undefined, variant: 'ghost' })
</script>

<template>
  <button
    type="button" data-ui-icon-button :class="[$style.button, $style[variant], { [$style.compact]: compact }]"
    :aria-label="label" :title="label" :aria-pressed="pressed"
    :aria-busy="busy || undefined" :disabled="disabled || busy"
  >
    <slot />
  </button>
</template>

<style module lang="scss">
.button {
  display: inline-grid;
  flex: none;
  place-items: center;
  inline-size: var(--control-size);
  block-size: var(--control-size);
  padding: 0;
  border: var(--border-width) solid transparent;
  border-radius: var(--radius-control);
  background: transparent;
  color: var(--color-text-secondary);
  cursor: pointer;
}

.button:hover:enabled, .button[aria-pressed='true'] {
  background: var(--color-hover);
  color: var(--color-accent);
}

.button:disabled {
  opacity: 0.6;
  cursor: default;
}

.button.primary {
  background: var(--fill-accent);
  color: var(--color-on-accent);
  border-radius: var(--radius-pill);
}

.button.primary:hover:enabled {
  filter: brightness(1.06);
}

.button.compact {
  inline-size: var(--control-size-compact, 2.25rem);
  block-size: var(--control-size-compact, 2.25rem);
}

@media (pointer: coarse) {
  .button.compact {
    inline-size: var(--control-size);
    block-size: var(--control-size);
  }
}
</style>
