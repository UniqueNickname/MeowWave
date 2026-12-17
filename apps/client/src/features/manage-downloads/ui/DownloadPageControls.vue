<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import { useI18n } from 'vue-i18n'
import { UiButton } from '../../../shared/ui'

defineProps<{ page: number; count: number; controls: string; label: string }>()
defineEmits<{ move: [direction: -1 | 1] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
</script>

<template>
  <nav v-if="count > 1" :class="$style.pages" :aria-label="label">
    <UiButton variant="ghost" :aria-controls="controls" :aria-disabled="page === 0" @click="$emit('move', -1)">
      {{ t('downloadsPreviousPage') }}
    </UiButton>
    <span aria-live="polite">{{ t('downloadsPageNumber', { current: page + 1, total: count }) }}</span>
    <UiButton variant="ghost" :aria-controls="controls" :aria-disabled="page + 1 >= count" @click="$emit('move', 1)">
      {{ t('downloadsNextPage') }}
    </UiButton>
  </nav>
</template>

<style module lang="scss">
.pages {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  justify-content: center;
  gap: var(--space-sm);
}

.pages [aria-disabled='true'] {
  opacity: 0.55;
}
</style>
