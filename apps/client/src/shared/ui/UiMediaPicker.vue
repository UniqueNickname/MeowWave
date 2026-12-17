<script setup lang="ts">
import { computed } from 'vue'
import UiAlbumCard from './UiAlbumCard.vue'
import UiButton from './UiButton.vue'

const props = defineProps<{
  title: string
  items: readonly { id: string; title: string; subtitle?: string; artwork?: string | null }[]
  submitLabel: string
  cancelLabel: string
  emptyLabel: string
  busy?: boolean
  error?: string
}>()
const emit = defineEmits<{ submit: []; cancel: [] }>()
const selected = defineModel<string>({ required: true })
const canSubmit = computed(() => !props.busy && props.items.some(item => item.id === selected.value))

function submit() {
  if (canSubmit.value) emit('submit')
}
</script>

<template>
  <form :class="$style.picker" :aria-label="title" :aria-busy="busy" @submit.prevent="submit">
    <h2 :class="$style.heading">
      {{ title }}
    </h2>
    <div v-if="items.length" :class="$style.grid">
      <UiAlbumCard
        v-for="item in items" :key="item.id" :title="item.title" :subtitle="item.subtitle" :artwork="item.artwork"
        :pressed="selected === item.id" :disabled="busy" @open="selected = item.id"
      >
        <template v-if="$slots.fallback" #fallback>
          <slot name="fallback" />
        </template>
      </UiAlbumCard>
    </div>
    <p v-else role="status">
      {{ emptyLabel }}
    </p>
    <p v-if="error" :class="$style.error" role="alert">
      {{ error }}
    </p>
    <div :class="$style.actions">
      <UiButton variant="ghost" :disabled="busy" @click="$emit('cancel')">
        {{ cancelLabel }}
      </UiButton>
      <UiButton type="submit" variant="primary" :disabled="!canSubmit">
        {{ submitLabel }}
      </UiButton>
    </div>
  </form>
</template>

<style module lang="scss">
@use '../styles/typography' as type;

.picker {
  display: grid;
  gap: var(--space-md);
}

.heading {
  margin: 0;
  overflow-wrap: anywhere;

  @include type.text-style(section);
}

.grid {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(min(100%, 7.5rem), 1fr));
  gap: var(--space-sm);
  max-block-size: min(52vh, 24rem);
  overflow: auto;
  padding: var(--space-xs);
}

.actions {
  display: flex;
  flex-wrap: wrap;
  justify-content: flex-end;
  gap: var(--space-sm);
}

.error {
  margin: 0;
  color: var(--color-error);
}
</style>
