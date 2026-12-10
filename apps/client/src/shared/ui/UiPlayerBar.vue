<template>
  <div :class="$style.player">
    <div :class="$style.track"><slot name="track" /></div>
    <div :class="$style.center">
      <div :class="$style.transport"><slot name="transport" /></div>
      <div :class="$style.progress"><slot name="progress" /></div>
    </div>
    <div :class="$style.actions"><slot name="actions" /></div>
    <div v-if="$slots.feedback" :class="$style.feedback"><slot name="feedback" /></div>
  </div>
</template>

<style module lang="scss">
.player {
  display: grid;
  grid-template-columns: minmax(0, 1fr) minmax(0, 1.65fr) minmax(0, 1fr);
  align-items: center;
  gap: var(--space-xs) var(--space-md);
  padding: var(--space-xs) var(--space-md);
  background: var(--color-surface);
  border: var(--border-width) solid var(--color-panel-border);
  border-radius: var(--radius-panel);
}

.track, .transport, .progress, .actions {
  display: flex;
  align-items: center;
  gap: var(--space-sm);
  min-inline-size: 0;
}

.center {
  display: grid;
  gap: var(--space-xs);
  min-inline-size: 0;
}

.transport {
  justify-content: center;
}

.actions {
  justify-content: flex-end;
  flex-wrap: wrap;
}

.feedback {
  grid-column: 1 / -1;
}

@media (width <= 760px) {
  .player {
    grid-template-columns: minmax(0, 1fr) auto;
  }

  .center {
    grid-column: 1 / -1;
    grid-row: 2;
  }
}
</style>
