<script setup lang="ts">
import { ref, watchSyncEffect } from 'vue'
import { useI18n } from 'vue-i18n'
import { applyLocale, type AppLocale, type Messages } from '../shared/i18n'
import { isNativeApp } from '../shared/platform'
import { applyTheme, getInitialTheme, type Theme } from '../shared/theme'
import AuthPanel from './AuthPanel.vue'
import RuntimeStatus from './RuntimeStatus.vue'

const { locale, t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const theme = ref<Theme>(getInitialTheme())

watchSyncEffect(() => applyLocale(locale.value))
watchSyncEffect(() => applyTheme(theme.value))
</script>

<template>
  <main class="shell">
    <h1>MeowWave</h1>
    <AuthPanel v-if="isNativeApp()" class="panel" />
    <section class="panel" aria-labelledby="appearance-heading">
      <h2 id="appearance-heading">{{ t('appearance') }}</h2>
      <label class="setting" for="locale">
        {{ t('language') }}
        <select id="locale" v-model="locale">
          <option value="en" lang="en">English</option>
          <option value="ru" lang="ru">Русский</option>
        </select>
      </label>
      <label class="setting" for="theme">
        {{ t('theme') }}
        <select id="theme" v-model="theme">
          <option value="system">{{ t('system') }}</option>
          <option value="light">{{ t('light') }}</option>
          <option value="dark">{{ t('dark') }}</option>
        </select>
      </label>
    </section>
    <RuntimeStatus class="panel" />
  </main>
</template>

<style scoped>
.shell {
  max-inline-size: 40rem;
  margin-inline: auto;
  padding: var(--space-lg);
}

h1 {
  margin-block: 0 var(--space-lg);
  font-size: 2rem;
  letter-spacing: -0.035em;
}

.panel {
  padding: var(--space-lg);
  border: 1px solid var(--color-border, GrayText);
  border-radius: var(--radius-panel);
  background: var(--color-surface, Canvas);
}

.panel + .panel {
  margin-block-start: var(--space-md);
}

h2 {
  margin-block: 0 var(--space-md);
  font-size: 1.125rem;
}

.setting {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(min(100%, 12rem), 1fr));
  align-items: center;
  gap: var(--space-sm);
  color: var(--color-text-secondary, CanvasText);
}

.setting + .setting {
  margin-block-start: var(--space-md);
}

select {
  min-block-size: var(--control-size);
  min-inline-size: 0;
  padding-inline: var(--space-sm);
  border: 1px solid var(--color-border, GrayText);
  border-radius: var(--radius-control);
  background: var(--color-background, Canvas);
  color: var(--color-text-primary, CanvasText);
  font: inherit;
}

select:focus-visible {
  outline: 2px solid var(--color-focus, Highlight);
  outline-offset: 2px;
}
</style>
