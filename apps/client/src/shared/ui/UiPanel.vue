<template>
  <section :class="$style.panel">
    <slot />
  </section>
</template>

<style module lang="scss">
.panel {
  min-inline-size: 0;
  padding: var(--space-lg);
  border: var(--border-width) solid var(--color-panel-border);
  border-radius: var(--radius-panel);
  background: var(--color-surface);
  background-image: var(--fill-panel);
  box-shadow: var(--panel-shadow);
}
</style>
