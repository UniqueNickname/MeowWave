<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import { FileText, FolderOpen, Music } from '@lucide/vue'
import { useI18n } from 'vue-i18n'
import { UiButton } from '../../../shared/ui'

defineProps<{ localSupported: boolean }>()
const source = defineModel<'yandex' | 'file' | 'local'>({ required: true })
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
</script>

<template>
  <div :class="$style.tabs" role="group" :aria-label="t('importSourceHeading')">
    <UiButton :variant="source === 'yandex' ? 'primary' : 'soft'" :aria-pressed="source === 'yandex'" @click="source = 'yandex'">
      <Music :size="18" aria-hidden="true" />
      {{ t('importYandexTitle') }}
    </UiButton>
    <UiButton :variant="source === 'file' ? 'primary' : 'soft'" :aria-pressed="source === 'file'" @click="source = 'file'">
      <FileText :size="18" aria-hidden="true" />
      {{ t('importFileSource') }}
    </UiButton>
    <UiButton v-if="localSupported" :variant="source === 'local' ? 'primary' : 'soft'" :aria-pressed="source === 'local'" @click="source = 'local'">
      <FolderOpen :size="18" aria-hidden="true" />
      {{ t('localAudioScan.title') }}
    </UiButton>
  </div>
</template>

<style module lang="scss">
.tabs {
  display: flex;
  flex-wrap: wrap;
  gap: var(--space-sm);
}
</style>
