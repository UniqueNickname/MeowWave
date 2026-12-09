<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { Theme } from '../../../shared/theme'
import { useI18n } from 'vue-i18n'
import { themeOptions } from '../../../shared/theme'
import { UiPanel } from '../../../shared/ui'
import AutoDownloadSettings from './AutoDownloadSettings.vue'
import RuntimeStatus from './RuntimeStatus.vue'

const theme = defineModel<Theme>({ required: true })
const { locale, t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
</script>

<template>
  <div :class="$style.preferences">
    <UiPanel aria-labelledby="appearance-heading">
      <h2 id="appearance-heading">
        {{ t('appearance') }}
      </h2>
      <label :class="$style.setting" for="locale">
        {{ t('language') }}
        <select id="locale" v-model="locale">
          <option value="en" lang="en">English</option>
          <option value="ru" lang="ru">Русский</option>
        </select>
      </label>
      <label :class="$style.setting" for="theme">
        {{ t('theme') }}
        <select id="theme" v-model="theme">
          <option v-for="(label, value) in themeOptions" :key="value" :value="value">{{ t(label) }}</option>
        </select>
      </label>
    </UiPanel>
    <AutoDownloadSettings />
    <UiPanel aria-labelledby="runtime-heading">
      <RuntimeStatus />
    </UiPanel>
  </div>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.preferences {
  display: grid;
  gap: var(--space-md);
}

:where(.preferences) h2 {
  margin: 0 0 var(--space-md);

  @include type.text-style(section);
}

.setting {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(min(100%, 9rem), 1fr));
  align-items: center;
  gap: var(--space-sm);
  color: var(--color-text-secondary);
}

.setting + .setting {
  margin-block-start: var(--space-md);
}

:where(.preferences) select {
  min-block-size: var(--control-size);
  inline-size: 100%;
  padding-inline: var(--space-sm);
  border: 1px solid var(--color-border);
  border-radius: var(--radius-control);
  background: var(--color-field);
  color: var(--color-text-primary);
  font: inherit;
}
</style>
