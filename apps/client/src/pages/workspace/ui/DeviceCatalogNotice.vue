<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import { useI18n } from 'vue-i18n'
import { UiButton } from '../../../shared/ui'

const emit = defineEmits<{ enable: [] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
</script>

<template>
  <UiButton variant="ghost" @click="emit('enable')">
    {{ t('deviceCatalogOnlineActions') }}
  </UiButton>
</template>
