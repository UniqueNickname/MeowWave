<script setup lang="ts">
import { X } from '@lucide/vue'
import { ref } from 'vue'
import { useI18n } from 'vue-i18n'
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { Theme } from '../../../shared/theme'
import { UiButton } from '../../../shared/ui'
import PreferencesPanel from './PreferencesPanel.vue'

const theme = defineModel<Theme>({ required: true })
const dialog = ref<HTMLDialogElement>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
defineExpose({ open: () => dialog.value?.showModal() })
</script>

<template>
  <dialog ref="dialog" aria-labelledby="settings-heading">
    <header>
      <h2 id="settings-heading">{{ t('settings') }}</h2>
      <UiButton variant="ghost" :aria-label="t('close')" @click="dialog?.close()">
        <X :size="21" aria-hidden="true" />
      </UiButton>
    </header>
    <PreferencesPanel v-model="theme" />
  </dialog>
</template>

<style scoped>
dialog {
  inline-size: min(calc(100% - 2rem), 38rem);
  max-block-size: calc(100vh - 2rem);
  max-block-size: calc(100dvh - 2rem);
  background: var(--color-elevated);
  color: var(--color-text-primary);
  padding: var(--space-md);
  border: 1px solid var(--color-panel-border);
  border-radius: var(--radius-panel);
}
dialog::backdrop { backdrop-filter: blur(5px); }
header { display: flex; align-items: center; justify-content: space-between; gap: var(--space-sm); margin-block-end: var(--space-sm); }
h2 { margin: 0; padding-inline-start: var(--space-sm); }
</style>
