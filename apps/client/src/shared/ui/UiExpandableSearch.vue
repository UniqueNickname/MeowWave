<script setup lang="ts">
import { Search, X } from '@lucide/vue'
import { nextTick, ref, watch } from 'vue'
import UiField from './UiField.vue'
import UiIconButton from './UiIconButton.vue'

const props = defineProps<{ id: string; label: string; submitLabel: string; closeLabel: string }>()
const query = defineModel<string>({ required: true })
const expanded = defineModel<boolean>('expanded', { required: true })
const draft = ref('')
const field = ref<InstanceType<typeof UiField>>()
const toggle = ref<InstanceType<typeof UiIconButton>>()

watch(expanded, async (open) => {
  if (!open) return
  draft.value = query.value
  await nextTick()
  if (expanded.value) field.value?.focus({ preventScroll: true })
})

async function close(submit = false) {
  if (submit) query.value = draft.value.trim()
  expanded.value = false
  await nextTick()
  if (!expanded.value) toggle.value?.$el.focus({ preventScroll: true })
}
</script>

<template>
  <div :class="$style.search">
    <UiIconButton
      v-if="!expanded" :id="`${props.id}-toggle`" ref="toggle" compact
      :class="$style.toggle" :label="query ? `${label}: ${query}` : label"
      :pressed="Boolean(query)" :aria-expanded="false" @click="expanded = true"
    >
      <Search :size="18" aria-hidden="true" />
    </UiIconButton>
    <form v-else :class="$style.form" role="search" :aria-label="label" @submit.prevent="close(true)" @keydown.esc.stop.prevent="close()">
      <UiField :id="id" ref="field" v-model="draft" :label="label" :icon-submit-label="submitLabel" type="search" inline-label>
        <template #icon>
          <Search :size="18" aria-hidden="true" />
        </template>
      </UiField>
      <UiIconButton compact :label="closeLabel" @click="close()">
        <X :size="18" aria-hidden="true" />
      </UiIconButton>
    </form>
  </div>
</template>

<style module lang="scss">
.search {
  display: flex;
  justify-content: end;
  align-items: center;
  inline-size: var(--expandable-search-size, var(--control-size-compact));
  min-inline-size: 0;
  max-inline-size: 100%;
  flex: none;
  block-size: var(--expandable-search-size, var(--control-size-compact));
}

.toggle {
  inline-size: var(--expandable-search-size, var(--control-size-compact));
  block-size: var(--expandable-search-size, var(--control-size-compact));
  border: var(--border-width) solid var(--color-border);
  border-radius: var(--radius-pill);
  background: var(--color-field);
}

.form {
  position: absolute;
  inset-inline: 0;
  inset-block-start: 50%;
  transform: translateY(-50%);
  z-index: 1;
  display: flex;
  align-items: center;
  gap: var(--space-xs);
  inline-size: 100%;
  min-inline-size: 0;
  overflow: hidden;
  animation: search-open var(--motion-duration) var(--motion-ease);
}

@keyframes search-open {
  from {
    scale: 0.75 1;
    opacity: 0;
  }

  to {
    scale: 1;
    opacity: 1;
  }
}

.form > :first-child {
  flex: 1 1 0;
  min-inline-size: 0;
}

@media (pointer: coarse) {
  .search, .toggle {
    inline-size: var(--control-size);
    block-size: var(--control-size);
  }
}

@media (prefers-reduced-motion: reduce) {
  .form {
    animation: none;
  }
}
</style>
