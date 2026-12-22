<script setup lang="ts">
defineProps<{ id: string; label: string; disabled?: boolean }>()
const model = defineModel<boolean>({ required: true })
</script>

<template>
  <button
    :id="id" type="button" role="switch" :aria-label="label" :aria-checked="model" :disabled="disabled"
    :class="$style.switch" @click="model = !model"
  >
    <span :class="$style.thumb" aria-hidden="true" />
  </button>
</template>

<style module lang="scss">
.switch {
  display: inline-flex;
  flex: none;
  align-items: center;
  inline-size: var(--ag-switch-width, 3rem);
  block-size: var(--ag-switch-height, 1.75rem);
  padding: var(--ag-switch-padding, 3px);
  border: var(--border-width) solid var(--color-border);
  border-radius: var(--radius-pill);
  background: var(--ag-switch-off, var(--color-field));
  color: var(--color-text-secondary);
  cursor: pointer;
}

.switch[aria-checked='true'] {
  border-color: var(--color-accent);
  background: var(--color-accent);
  color: var(--color-on-accent);
}

.thumb {
  inline-size: var(--ag-switch-thumb, 1.25rem);
  block-size: var(--ag-switch-thumb, 1.25rem);
  border-radius: 50%;
  background: currentcolor;
}

.switch[aria-checked='true'] .thumb {
  margin-inline-start: auto;
}

.switch:disabled {
  opacity: 0.6;
  cursor: default;
}
</style>
