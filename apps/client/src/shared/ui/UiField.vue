<script setup lang="ts">
import { ref } from 'vue'
import { Eye, EyeOff } from '@lucide/vue'

defineProps<{
  id: string
  label: string
  type?: 'text' | 'password' | 'url' | 'search'
  autocomplete?: string
  required?: boolean
  disabled?: boolean
  maxLength?: number
  keyShortcut?: string
  inlineLabel?: boolean
  revealLabel?: string
  concealLabel?: string
}>()
const model = defineModel<string>({ required: true })
const visible = ref(false)
const input = ref<HTMLInputElement>()
defineExpose({ focus: () => input.value?.focus() })
</script>

<template>
  <div class="field">
    <label :for="id" :class="{ 'screen-reader': inlineLabel }">{{ label }}</label>
    <div class="control">
      <span v-if="$slots.icon" class="icon" aria-hidden="true"><slot name="icon" /></span>
      <input :id="id" ref="input" v-model="model" :type="visible ? 'text' : type ?? 'text'"
        :required="required" :disabled="disabled" :autocomplete="autocomplete"
        :maxlength="maxLength"
        :aria-keyshortcuts="keyShortcut"
        :placeholder="inlineLabel ? label : undefined" :spellcheck="false">
      <button v-if="type === 'password' && revealLabel" class="reveal" type="button" :disabled="disabled"
        :aria-label="visible ? concealLabel : revealLabel" @click="visible = !visible">
        <EyeOff v-if="visible" :size="19" aria-hidden="true" />
        <Eye v-else :size="19" aria-hidden="true" />
      </button>
    </div>
  </div>
</template>

<style scoped>
.field { display: grid; gap: var(--space-xs); min-inline-size: 0; }
label { color: var(--color-text-secondary); font-size: 0.875rem; font-weight: 600; }
.screen-reader { position: absolute; inline-size: 1px; block-size: 1px; overflow: hidden; clip-path: inset(50%); }
.control {
  display: flex;
  min-block-size: var(--control-size);
  align-items: center;
  gap: 0.7rem;
  padding-inline: var(--space-md);
  border: 1px solid var(--color-border);
  border-radius: var(--radius-control);
  background: var(--color-field);
}
.control:focus-within { border-color: var(--color-focus); }
.icon { display: grid; color: var(--color-text-secondary); }
input { inline-size: 100%; min-inline-size: 0; align-self: stretch; padding: 0; border: 0; background: transparent; color: var(--color-text-primary); font: inherit; }
input::placeholder { color: var(--color-text-muted); opacity: 1; }
.reveal { display: grid; place-items: center; flex: 0 0 auto; min-block-size: var(--control-size); min-inline-size: var(--control-size); margin-inline-end: calc(-1 * var(--space-md)); padding: 0; border: 0; background: transparent; color: var(--color-text-secondary); cursor: pointer; border-radius: var(--radius-control); }
</style>
