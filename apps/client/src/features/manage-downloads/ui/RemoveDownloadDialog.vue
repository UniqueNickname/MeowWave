<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import { useI18n } from 'vue-i18n'
import { UiButton, UiModal } from '../../../shared/ui'

const props = defineProps<{ title: string; busy: boolean }>()
const emit = defineEmits<{ keep: []; remove: [] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
function keep() {
  if (!props.busy) emit('keep')
}
</script>

<template>
  <UiModal
    :dismissible="!busy" aria-labelledby="remove-download-title"
    aria-describedby="remove-download-description" @close="keep"
  >
    <h2 id="remove-download-title">{{ t('downloadRemoveTitle') }}</h2>
    <p id="remove-download-description">{{ t('downloadRemoveDescription', { title }) }}</p>
    <div :class="$style.actions">
      <UiButton id="keep-download" autofocus :disabled="busy" @click="keep">
        {{ t('downloadKeep') }}
      </UiButton>
      <UiButton id="confirm-remove-download" variant="primary" :disabled="busy" @click="$emit('remove')">
        {{ t('downloadRemove') }}
      </UiButton>
    </div>
  </UiModal>
</template>

<style module lang="scss">
h2 {
  margin-block: 0 var(--space-sm);
  font-size: 1.125rem;
}

p {
  margin-block: 0 var(--space-lg);
  color: var(--color-text-secondary);
  overflow-wrap: anywhere;
}

.actions {
  display: flex;
  justify-content: flex-end;
  flex-wrap: wrap;
  gap: var(--space-sm);
}
</style>
