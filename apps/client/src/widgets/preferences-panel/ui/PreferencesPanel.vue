<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { Theme } from '../../../shared/theme'
import { SlidersHorizontal } from '@lucide/vue'
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { usePlatformCapabilities } from '../../../shared/platform'
import { themeOptions } from '../../../shared/theme'
import { UiDisclosure, UiPanel, UiSelect } from '../../../shared/ui'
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
    <div :class="$style.appearance">
      <UiPanel :class="$style.language" aria-labelledby="appearance-heading">
        <h2 id="appearance-heading">
          <SlidersHorizontal :size="20" aria-hidden="true" /><span>{{ t('appearance') }}</span>
        </h2>
        <div :class="$style.selects">
          <div :class="$style.setting">
            <label for="locale">{{ t('language') }}</label>
            <UiSelect id="locale" v-model="locale" :label="t('language')" :options="languageOptions" />
          </div>
          <div v-if="themes.length > 1" :class="$style.setting">
            <label for="theme">{{ t('theme') }}</label>
            <UiSelect id="theme" v-model="theme" :label="t('theme')" :options="themes" />
          </div>
        </div>
      </UiPanel>
      <BackgroundSettings :non-default-background="nonDefaultBackground" />
      <UiDisclosure v-if="capabilities?.downloads" :label="t('runtime')" compact :class="$style.runtime">
        <RuntimeStatus />
      </UiDisclosure>
      <UiPanel v-else aria-labelledby="runtime-heading">
        <RuntimeStatus />
      </UiPanel>
    </div>
    <div v-if="capabilities?.downloads" :class="$style.downloads">
      <AutoDownloadSettings />
    </div>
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


.appearance {
  display: grid;
  align-content: start;
  gap: var(--space-md);
}

.preferences h2 {
  display: flex;
  align-items: center;
  gap: 12px;
}

.selects {
  display: grid;
  gap: var(--space-md);
}

@media (width > 46rem) {
  :global(:root[data-ambient-desktop]) .preferences {
    grid-template-columns: repeat(auto-fit, minmax(min(100%, 28rem), 1fr));
    gap: 0;
  }

  :global(:root[data-ambient-desktop]) :is(.appearance, .downloads) > section {
    background: transparent;
    border: 0;
    box-shadow: none;
    padding: 0;
  }

  :global(:root[data-ambient-desktop]) .appearance {
    gap: 14px;
    padding-inline-end: 32px;
  }

  :global(:root[data-ambient-desktop]) .appearance:has(+ .downloads) {
    border-inline-end: 1px solid var(--glass-border);
  }

  :global(:root[data-ambient-desktop]) .downloads {
    padding-inline-start: 32px;
  }

  :global(:root[data-ambient-desktop]) .selects {
    grid-template-columns: repeat(auto-fit, minmax(min(100%, 11rem), 1fr));
    gap: 18px;
  }

  :global(:root[data-ambient-desktop]) .setting {
    grid-template-columns: minmax(0, 1fr);
    gap: 4px;
    margin: 0;
  }

  :global(:root[data-ambient-desktop]) .runtime {
    background: transparent;
  }

  :global(:root[data-ambient-desktop]) .language h2 svg {
    box-sizing: content-box;
    padding: 9px;
    border-radius: 12px;
    border: 1px solid var(--glass-border);
    background: var(--ag-control-fill);
    color: var(--color-accent);
  }
}

@container (width < 950px) {
  :global(:root[data-ambient-desktop]) .appearance:has(+ .downloads) {
    padding-inline-end: 0;
    border: 0;
  }

  :global(:root[data-ambient-desktop]) .downloads {
    padding: 24px 0 0;
    border-block-start: 1px solid var(--glass-border);
    margin-block-start: 16px;
  }
}
</style>
