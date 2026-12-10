<script setup lang="ts">
import type { Theme } from '../../../shared/theme'
import { Upload } from '@lucide/vue'
import { useI18n } from 'vue-i18n'
import { UiButton, UiPanel } from '../../../shared/ui'
import { PreferencesPanel } from '../../../widgets/preferences-panel'

defineProps<{ canImport?: boolean }>()
defineEmits<{ openImport: [] }>()
const { t } = useI18n()
const theme = defineModel<Theme>({ required: true })
</script>

<template>
  <PreferencesPanel v-model="theme" />
  <UiPanel v-if="canImport" :class="$style.import">
    <UiButton id="open-import" @click="$emit('openImport')">
      <Upload :size="18" aria-hidden="true" /> {{ t('importCollection') }}
    </UiButton>
  </UiPanel>
</template>

<style module lang="scss">
.import {
  margin-block-start: var(--space-md);
  padding: var(--space-md);
}
</style>
