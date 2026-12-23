<script setup lang="ts">
import type { AppLocale, Messages } from '../i18n'
import { Copy, Minus, Square, X } from '@lucide/vue'
import { useI18n } from 'vue-i18n'
import { useWindowChrome } from '../platform'
import { notify } from './notifications'
import UiIconButton from './UiIconButton.vue'

const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const { available, maximized, busy, run } = useWindowChrome()

async function perform(action: Parameters<typeof run>[0]) {
  try {
    await run(action)
  } catch {
    notify.error(t('windowActionFailed'))
  }
}
</script>

<template>
  <div v-if="available" :class="$style.controls" role="group" :aria-label="t('windowControls')">
    <UiIconButton id="window-close" :class="$style.close" :label="t('windowClose')" compact :aria-disabled="busy || undefined" @click="perform('close')">
      <X :size="17" aria-hidden="true" />
    </UiIconButton>
    <UiIconButton id="window-maximize" :label="t(maximized ? 'windowRestore' : 'windowMaximize')" compact :aria-disabled="busy || undefined" @click="perform('toggleMaximize')">
      <Copy v-if="maximized" :size="15" aria-hidden="true" />
      <Square v-else :size="15" aria-hidden="true" />
    </UiIconButton>
    <UiIconButton id="window-minimize" :label="t('windowMinimize')" compact :aria-disabled="busy || undefined" @click="perform('minimize')">
      <Minus :size="17" aria-hidden="true" />
    </UiIconButton>
  </div>
</template>

<style module lang="scss">
@use '../styles/breakpoints' as screen;

.controls {
  --control-size-compact: var(--window-control-size, 2.625rem);

  display: inline-flex;
  flex: none;
  align-items: center;
  padding: var(--space-xs);
  border: var(--border-width) solid var(--glass-border);
  border-radius: var(--radius-pill);
  background: var(--ag-window-fill, var(--glass-fill));
}

@media (width > 77rem) {
  :global(:root[data-ambient-desktop]) .controls {
    gap: 2px;
    padding: 3px 4px;
  }
}

.controls .close {
  color: var(--color-rose);
}

.controls .close:hover:enabled {
  color: var(--color-error);
}

@include screen.screen-max(phone) {
  .controls {
    --control-size-compact: 2.25rem;
  }
}
</style>
