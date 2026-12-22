<script setup lang="ts">
defineProps<{ expanded?: boolean }>()
</script>

<template>
  <div :class="[$style.player, { [$style.expanded]: expanded }]">
    <div :class="$style.track">
      <slot name="track" />
    </div>
    <div :class="$style.center">
      <div :class="$style.transport">
        <slot name="transport" />
      </div>
      <div :class="$style.progress">
        <slot name="progress" />
      </div>
    </div>
    <div :class="$style.actions">
      <slot name="actions" />
    </div>
  </div>
</template>

<style module lang="scss">
.player {
  display: grid;
  grid-template-columns: minmax(0, 1fr) minmax(0, 1.65fr) minmax(0, 1fr);
  align-items: center;
  gap: 0 var(--space-sm);
  padding: var(--space-sm) var(--space-md);
  min-block-size: 6rem;
  background: var(--workspace-surface, var(--color-surface));
  background-image: var(--fill-panel);
  border: var(--panel-border-width) solid var(--glass-border, var(--color-panel-border));
  box-shadow: var(--panel-shadow);
  border-radius: var(--workspace-panel-radius, var(--radius-control));
}

.track, .transport, .progress, .actions {
  display: flex;
  align-items: center;
  gap: var(--space-sm);
  min-inline-size: 0;
}

.center {
  display: grid;
  gap: 0;
  min-inline-size: 0;
}

.transport {
  justify-content: center;
  gap: var(--space-xs);
}

.progress {
  gap: var(--space-xs);
}

.actions {
  justify-content: flex-end;
  gap: var(--space-xs);
  flex-wrap: wrap;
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

.player.expanded {
  grid-template-columns: minmax(0, 1fr);
  gap: var(--space-sm);
  padding: 0;
  border: 0;
  background: transparent;
}

.expanded .center {
  grid-column: auto;
  grid-row: auto;
  gap: var(--space-sm);
}

.expanded .progress {
  grid-row: 1;
}

.expanded .transport, .expanded .actions {
  justify-content: center;
  gap: var(--space-sm);
}
</style>
