<script setup lang="ts">
import { ChartNoAxesCombined, ChevronRight, History, RadioTower, SlidersHorizontal } from '@lucide/vue'
import { useI18n } from 'vue-i18n'
import { UiPanel } from '../../../shared/ui'

defineProps<{ username: string }>()
const emit = defineEmits<{ account: [], general: [], sources: [], history: [], statistics: [] }>()
const { t } = useI18n()
</script>

<template>
  <div :class="$style.index">
    <UiPanel :class="$style.profile">
      <button type="button" :class="$style.account" @click="emit('account')">
        <span :class="$style.avatar" aria-hidden="true">{{ username.slice(0, 1).toUpperCase() }}</span>
        <span :class="$style.copy">
          <strong>{{ username }}</strong>
          <span>{{ t('settingsAccount') }}</span>
        </span>
        <ChevronRight :size="22" aria-hidden="true" />
      </button>
    </UiPanel>
    <UiPanel :class="$style.links">
      <button type="button" @click="emit('general')">
        <span :class="$style.icon"><SlidersHorizontal :size="23" /></span>
        <span :class="$style.copy"><strong>{{ t('settingsGeneral') }}</strong><span>{{ t('settingsGeneralDescription') }}</span></span>
        <ChevronRight :size="20" />
      </button>
      <button type="button" @click="emit('sources')">
        <span :class="$style.icon"><RadioTower :size="23" /></span>
        <span :class="$style.copy"><strong>{{ t('androidSources.title') }}</strong><span>{{ t('androidSources.subtitle') }}</span></span>
        <ChevronRight :size="20" />
      </button>
      <button type="button" @click="emit('history')">
        <span :class="$style.icon"><History :size="23" /></span>
        <span :class="$style.copy"><strong>{{ t('androidPersonal.history') }}</strong></span>
        <ChevronRight :size="20" />
      </button>
      <button type="button" @click="emit('statistics')">
        <span :class="$style.icon"><ChartNoAxesCombined :size="23" /></span>
        <span :class="$style.copy"><strong>{{ t('androidPersonal.statistics') }}</strong></span>
        <ChevronRight :size="20" />
      </button>
    </UiPanel>
  </div>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.index {
  display: grid;
  gap: 16px;
}

.profile {
  padding: 0 17px;
}

.account, .links button {
  display: grid;
  grid-template-columns: auto minmax(0, 1fr) auto;
  align-items: center;
  inline-size: 100%;
  gap: 14px;
  min-inline-size: 0;
  color: var(--color-text-primary);
  background: transparent;
  border: 0;

  @include type.text-align-start;

  padding: 0;
}

.account {
  min-block-size: 96px;
}

.avatar {
  display: grid;
  place-items: center;
  inline-size: 62px;
  block-size: 62px;
  border-radius: 50%;
  color: var(--color-on-accent);
  background: var(--ag-mobile-avatar-fill);

  @include type.text-style(title);
  @include type.text-weight(bold);
}

.copy {
  display: grid;
  min-inline-size: 0;
  gap: 4px;
  overflow-wrap: anywhere;
}

.account strong {
  @include type.text-style(section);
  @include type.text-weight(bold);
}

.copy span {
  color: var(--color-text-secondary);

  @include type.text-style(secondary);
}

.links {
  padding: 6px 17px;
}

.links button {
  min-block-size: 86px;

  @include type.text-style(body);
}

.links button + button {
  border-block-start: 1px solid var(--glass-border);
}

.icon {
  display: grid;
  place-items: center;
  inline-size: 44px;
  block-size: 44px;
  border-radius: 16px;
  background: var(--ag-mobile-row-active);
  color: var(--color-accent);
}

.account > svg, .links button > svg {
  color: var(--color-text-secondary);
}
</style>
