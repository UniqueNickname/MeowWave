<script setup lang="ts">
import { UiPanel } from '../../../shared/ui'

defineProps<{ title: string; caption?: string; columnNames: [string, string, string]; summaryTitle: string }>()
</script>

<template>
  <div :class="$style.dashboard">
    <UiPanel :class="$style.list">
      <header :class="$style.header">
        <h2>{{ title }}</h2>
        <span v-if="caption">{{ caption }}</span>
      </header>
      <div :class="$style.columns" aria-hidden="true">
        <span v-for="name in columnNames" :key="name">{{ name }}</span>
      </div>
      <div :class="$style.content">
        <slot />
      </div>
    </UiPanel>
    <UiPanel :class="$style.summary">
      <header :class="$style.header">
        <h2>{{ summaryTitle }}</h2>
      </header>
      <div :class="$style.content">
        <slot name="summary" />
      </div>
      <footer v-if="$slots['summary-footer']" :class="$style.footer">
        <slot name="summary-footer" />
      </footer>
    </UiPanel>
  </div>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.dashboard {
  display: grid;
  flex: 1;
  grid-template-columns: minmax(0, 2.16fr) minmax(17rem, 1fr);
  gap: var(--workspace-gap);
  min-inline-size: 0;
  align-items: stretch;
}

.list, .summary {
  display: flex;
  flex-direction: column;
  min-inline-size: 0;
  min-block-size: 25rem;
  padding: clamp(0.75rem, 1.65vw, 1.625rem);
  gap: var(--space-sm);
  container-type: inline-size;
}

.content {
  // Source descriptions are visually hidden but still need a local containing block.
  position: relative;
  display: flex;
  flex: 1;
  min-inline-size: 0;
  flex-direction: column;
  gap: var(--space-sm);
}

.footer {
  flex: none;
}

.header {
  display: flex;
  flex-wrap: wrap;
  align-items: baseline;
  min-block-size: 3rem;
  gap: var(--space-sm) var(--space-xl);
  border-block-end: 1px solid var(--glass-border);
}

.header h2 {
  margin: 0;

  @include type.text-style(dashboard-heading);
  @include type.text-weight(extra-bold);
}

.header span {
  color: var(--color-text-secondary);

  @include type.text-style(body);
}

.columns {
  display: grid;
  grid-template-columns: minmax(0, 35%) minmax(0, 21%) minmax(0, 1fr);
  padding: 0.6rem var(--space-xs) 0.7rem;
  gap: var(--space-sm);
  color: var(--color-text-secondary);

  @include type.text-style(body);
  @include type.text-weight(bold);
}

@container (max-width: 39rem) {
  .columns {
    display: none;
  }
}

@container downloads-dashboard (min-width: 62rem) {
  .dashboard {
    min-block-size: 0;
  }

  .list, .summary {
    min-block-size: 0;
  }

  .content {
    min-block-size: 0;
    overflow: auto;
    overscroll-behavior-y: contain;
  }
}

@container downloads-dashboard (max-width: 62rem) {
  .dashboard {
    grid-template-columns: minmax(0, 1fr);
    flex: none;
  }

  .list, .summary {
    min-block-size: 0;
  }
}
</style>
