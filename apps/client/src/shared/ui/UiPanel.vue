<template>
  <section :class="$style.panel">
    <slot />
  </section>
</template>

<style module lang="scss">
.panel {
  min-inline-size: 0;
  padding: var(--space-lg);
  border: 1px solid var(--color-panel-border);
  border-radius: var(--radius-panel);
  background: var(--color-surface);
}
</style>
