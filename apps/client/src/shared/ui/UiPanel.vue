<template><section class="panel"><slot /></section></template>

<style scoped>
.panel {
  min-inline-size: 0;
  padding: var(--space-lg);
  border: 1px solid var(--color-panel-border);
  border-radius: var(--radius-panel);
  background: var(--color-surface);
}
</style>
