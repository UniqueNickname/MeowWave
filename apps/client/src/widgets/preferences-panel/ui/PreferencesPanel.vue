<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { Theme } from '../../../shared/theme'
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { usePlatformCapabilities } from '../../../shared/platform'
import { themeOptions } from '../../../shared/theme'
import { UiPanel, UiSelect } from '../../../shared/ui'
import AutoDownloadSettings from './AutoDownloadSettings.vue'
import BackgroundSettings from './BackgroundSettings.vue'
import RuntimeStatus from './RuntimeStatus.vue'

defineProps<{ nonDefaultBackground: boolean }>()
const capabilities = usePlatformCapabilities()
const theme = defineModel<Theme>({ required: true })
const { locale, t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const languageOptions: { value: AppLocale; label: string }[] = [{ value: 'en', label: 'English' }, { value: 'ru', label: 'Русский' }]
const themes = computed(() => (Object.keys(themeOptions) as Theme[]).map(value => ({ value, label: t(themeOptions[value]) })))
</script>

<template>
  <div :class="$style.preferences">
    <UiPanel aria-labelledby="appearance-heading">
      <h2 id="appearance-heading">
        {{ t('appearance') }}
      </h2>
      <div :class="$style.setting">
        <label for="locale">{{ t('language') }}</label>
        <UiSelect id="locale" v-model="locale" :label="t('language')" :options="languageOptions" />
      </div>
      <div v-if="themes.length > 1" :class="$style.setting">
        <label for="theme">{{ t('theme') }}</label>
        <UiSelect id="theme" v-model="theme" :label="t('theme')" :options="themes" />
      </div>
    </UiPanel>
    <BackgroundSettings :non-default-background="nonDefaultBackground" />
    <AutoDownloadSettings v-if="capabilities?.downloads" />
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

</style>
