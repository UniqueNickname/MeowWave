<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import { useI18n } from 'vue-i18n'
import { UiButton } from '../../../shared/ui'

defineEmits<{ openAccount: [] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
</script>

<template>
  <p role="status" :class="$style.notice">
    {{ t('authReauthRequired') }}
    <UiButton variant="ghost" @click="$emit('openAccount')">
      {{ t('authAccount') }}
    </UiButton>
  </p>
</template>

<style module lang="scss">
.notice {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--space-sm);
  padding-inline: var(--space-md);
}
</style>
