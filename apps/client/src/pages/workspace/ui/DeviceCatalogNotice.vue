<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import { useI18n } from 'vue-i18n'
import { UiButton } from '../../../shared/ui'

defineProps<{ canEnableServerActions: boolean }>()
const emit = defineEmits<{ enable: [] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
</script>

<template>
  <p role="status">
    {{ t('deviceCatalogLimits') }}
  </p>
  <UiButton v-if="canEnableServerActions" variant="ghost" @click="emit('enable')">
    {{ t('deviceCatalogOnlineActions') }}
  </UiButton>
</template>
