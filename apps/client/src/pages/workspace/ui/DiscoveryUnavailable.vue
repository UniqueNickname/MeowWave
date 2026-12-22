<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import { useI18n } from 'vue-i18n'
import { UiButton } from '../../../shared/ui'
defineProps<{ hasContent?: boolean }>()
const emit = defineEmits<{ retry: [] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
</script>

<template>
  <p role="status">
    {{ t(hasContent ? 'discoveryPartial' : 'catalogContentUnavailable') }}
  </p>
  <UiButton variant="ghost" @click="emit('retry')">
    {{ t('authRetry') }}
  </UiButton>
</template>
