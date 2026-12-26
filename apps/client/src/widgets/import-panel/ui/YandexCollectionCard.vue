<script setup lang="ts">
import { Heart, ListMusic, Radio } from '@lucide/vue'
import { UiButton } from '../../../shared/ui'

defineProps<{
  title: string
  description: string
  kind: 'likes' | 'playlist' | 'wave'
  action: string
  disabled?: boolean
  selected?: boolean
}>()
const emit = defineEmits<{ open: [] }>()
</script>

<template>
  <article :class="[$style.card, { [$style.selected]: selected }]">
    <div :class="$style.artwork" aria-hidden="true">
      <Heart v-if="kind === 'likes'" :size="30" />
      <Radio v-else-if="kind === 'wave'" :size="30" />
      <ListMusic v-else :size="30" />
    </div>
    <div :class="$style.info">
      <h3>{{ title }}</h3>
      <p>{{ description }}</p>
    </div>
    <UiButton :variant="selected ? 'primary' : 'soft'" :disabled="disabled" @click="emit('open')">
      {{ action }}
    </UiButton>
  </article>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.card {
  display: grid;
  grid-template-columns: auto minmax(0, 1fr);
  align-items: center;
  gap: var(--space-md);
  min-inline-size: 0;
  padding: var(--space-md);
  border: var(--border-width) solid var(--color-panel-border);
  border-radius: var(--radius-panel);
  background: var(--color-surface);
}

.card.selected {
  border-color: var(--color-accent);
}

.card > button {
  grid-column: 1 / -1;
  justify-self: start;
}

.artwork {
  display: grid;
  place-items: center;
  inline-size: 4rem;
  aspect-ratio: 1;
  border-radius: var(--radius-control);
  background: var(--fill-accent);
  color: var(--color-on-accent);
}

.info {
  display: grid;
  gap: var(--space-xs);
  min-inline-size: 0;
}

.info h3, .info p {
  margin: 0;
  overflow-wrap: anywhere;
}

.info p {
  color: var(--color-text-secondary);

  @include type.text-style(secondary);
}

:global(:root[data-ambient-desktop]) .card {
  grid-template-columns: auto minmax(0, 1fr) auto;
  padding: var(--space-sm);
  gap: var(--space-sm);
}

:global(:root[data-ambient-desktop]) .card > button {
  grid-column: auto;
}

:global(:root[data-ambient-desktop]) .artwork {
  inline-size: 3rem;
}
</style>
