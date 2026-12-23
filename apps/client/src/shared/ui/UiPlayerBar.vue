<script setup lang="ts">
defineProps<{ expanded?: boolean }>()
</script>

<template>
  <div data-player-bar :class="[$style.player, { [$style.expanded]: expanded }]">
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
  background-image: var(--ag-player-fill, var(--fill-panel));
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

@media (width > 77rem) {
  :global(:root[data-ambient-desktop]) .player:not(.expanded) {
    margin-block-start: 4px;
    min-block-size: 96px;
    block-size: 96px;
    grid-template-columns: minmax(0, 1fr) minmax(0, 42rem) minmax(0, 1fr);
    background-color: transparent;
  }

  :global(:root[data-ambient-desktop]) .player:not(.expanded) .track {
    gap: 16px;
  }

  :global(:root[data-ambient-desktop]) .player:not(.expanded) .center {
    align-self: stretch;
    align-content: start;
    gap: 8px;
  }

  :global(:root[data-ambient-desktop]) .player:not(.expanded) .transport {
    --control-size-compact: 44px;

    gap: 12px;
  }

  :global(:root[data-ambient-desktop]) .player:not(.expanded) .progress {
    gap: 20px;
  }

  :global(:root[data-ambient-desktop]) .player:not(.expanded) .actions {
    --control-size-compact: 42px;
  }
}
</style>
