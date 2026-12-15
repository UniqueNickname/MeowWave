<script setup lang="ts">
withDefaults(defineProps<{
  variant?: 'soft' | 'primary' | 'ghost'
  type?: 'button' | 'submit'
  disabled?: boolean
}>(), { variant: 'soft', type: 'button' })
</script>

<template>
  <button :class="[$style.button, $style[variant]]" :type="type" :disabled="disabled">
    <slot />
  </button>
</template>

<style module lang="scss">
@use '../styles/typography' as type;

.button {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  gap: var(--space-sm);
  min-block-size: var(--control-size);
  padding: var(--space-sm) var(--space-md);
  border: var(--border-width) solid var(--button-border-color, var(--color-border));
  border-radius: var(--radius-control);
  background: var(--color-field);
  color: var(--color-text-primary);

  @include type.text-inherit;
  @include type.text-weight(semibold);

  cursor: pointer;
}

.button:disabled {
  opacity: 0.65;
  cursor: default;
}

.soft:hover:enabled, .ghost:hover:enabled {
  background: var(--color-hover);
}

.primary {
  border-color: var(--border-primary);
  border-radius: var(--radius-pill);
  background: var(--fill-accent);
  color: var(--color-on-accent);
  box-shadow: var(--shadow-accent);
}

.primary:hover:enabled {
  filter: brightness(1.06);
}

.ghost {
  border-color: transparent;
  background: transparent;
  color: var(--color-accent);
}
</style>
