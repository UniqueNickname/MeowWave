<template>
  <section :class="$style.panel">
    <slot />
  </section>
</template>

<style module lang="scss">
.panel {
  min-inline-size: 0;
  padding: var(--space-lg);
  border: var(--panel-border-width) solid var(--glass-border, var(--color-panel-border));
  border-radius: var(--workspace-panel-radius, var(--radius-panel));
  background: var(--workspace-surface, var(--color-surface));
  background-image: var(--fill-panel);
  box-shadow: var(--panel-shadow);
}
</style>
