<script setup lang="ts">
import { Eye, EyeOff } from '@lucide/vue'
import { ref } from 'vue'

defineProps<{
  id: string
  label: string
  type?: 'text' | 'password' | 'url' | 'search'
  autocomplete?: string
  required?: boolean
  disabled?: boolean
  maxLength?: number
  rows?: number
  keyShortcut?: string
  inlineLabel?: boolean
  placeholder?: string
  iconSubmitLabel?: string
  revealLabel?: string
  concealLabel?: string
}>()
const model = defineModel<string>({ required: true })
const visible = ref(false)
const input = ref<HTMLInputElement | HTMLTextAreaElement>()
defineExpose({ focus: (options?: FocusOptions) => input.value?.focus(options) })
</script>

<template>
  <div :class="$style.field">
    <label :for="id" :class="{ [$style['screen-reader']]: inlineLabel }">{{ label }}</label>
    <div :class="$style.control">
      <button
        v-if="$slots.icon && iconSubmitLabel" :class="$style['icon-submit']" type="submit"
        :disabled="disabled" :aria-label="iconSubmitLabel" :title="iconSubmitLabel"
      >
        <slot name="icon" />
      </button>
      <span v-else-if="$slots.icon" :class="$style.icon" aria-hidden="true"><slot name="icon" /></span>
      <textarea
        v-if="rows" :id="id" ref="input" v-model="model"
        :rows="rows" :required="required" :disabled="disabled" :maxlength="maxLength"
      />
      <input
        v-else
        :id="id" ref="input" v-model="model" :type="visible ? 'text' : type ?? 'text'"
        :required="required" :disabled="disabled" :autocomplete="autocomplete"
        :maxlength="maxLength"
        :aria-keyshortcuts="keyShortcut"
        :placeholder="placeholder ?? (inlineLabel ? label : undefined)" :spellcheck="false"
      >
      <button
        v-if="type === 'password' && revealLabel" :class="$style.reveal" type="button" :disabled="disabled"
        :aria-label="visible ? concealLabel : revealLabel" @click="visible = !visible"
      >
        <EyeOff v-if="visible" :size="19" aria-hidden="true" />
        <Eye v-else :size="19" aria-hidden="true" />
      </button>
    </div>
  </div>
</template>

<style module lang="scss">
@use '../styles/typography' as type;

.field {
  display: grid;
  gap: var(--space-xs);
  min-inline-size: 0;
}

:where(.field) label {
  color: var(--color-text-secondary);

  @include type.text-style(secondary);
  @include type.text-weight(semibold);
}

.screen-reader {
  position: absolute;
  inline-size: 1px;
  block-size: 1px;
  overflow: hidden;
  clip-path: inset(50%);
}

.control {
  display: flex;
  min-block-size: var(--ag-field-size, var(--control-size));
  align-items: center;
  gap: 0.7rem;
  padding-inline: var(--space-md);
  border: var(--border-width) solid var(--ag-control-border, var(--color-border));
  border-radius: var(--ag-field-radius, var(--radius-control));
  background: var(--ag-field-fill, var(--color-field));
}

.control:focus-within {
  box-shadow: var(--ag-focus-ring, none);
  border-color: var(--color-focus);
}

.control :is(input, textarea):focus {
  outline: none;
  box-shadow: none;
}

.reveal:focus-visible {
  outline-offset: -3px;
}

.icon {
  display: grid;
  color: var(--color-text-secondary);
}

.icon-submit {
  display: grid;
  flex: none;
  place-items: center;
  align-self: stretch;
  min-inline-size: var(--control-size);
  margin-inline: calc(-1 * var(--space-md)) -0.5rem;
  padding: 0;
  border: 0;
  border-radius: var(--radius-control);
  background: transparent;
  color: var(--color-text-secondary);
  cursor: pointer;
}

.icon-submit:hover:enabled, .icon-submit:focus-visible {
  color: var(--color-accent);
}

.icon-submit:focus-visible {
  outline-offset: -3px;
}

.icon-submit:disabled {
  cursor: default;
  opacity: 0.6;
}

:where(.field) :is(input, textarea) {
  inline-size: 100%;
  min-inline-size: 0;
  align-self: stretch;
  padding: 0;
  border: 0;
  background: transparent;
  color: var(--color-text-primary);

  @include type.text-inherit;
}

:where(.field) textarea {
  padding-block: var(--space-sm);
  resize: vertical;
}

:where(.field) input::placeholder {
  color: var(--color-text-muted);
  opacity: 1;
}

.reveal {
  display: grid;
  place-items: center;
  flex: 0 0 auto;
  min-block-size: var(--control-size);
  min-inline-size: var(--control-size);
  margin-inline-end: calc(-1 * var(--space-md));
  padding: 0;
  border: 0;
  background: transparent;
  color: var(--color-text-secondary);
  cursor: pointer;
  border-radius: var(--radius-control);
}
</style>
