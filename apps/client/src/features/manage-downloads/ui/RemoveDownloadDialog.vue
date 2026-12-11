<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import { onBeforeUnmount, onMounted, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { UiButton } from '../../../shared/ui'

const props = defineProps<{ title: string; busy: boolean }>()
const emit = defineEmits<{ keep: []; remove: [] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const dialog = ref<HTMLDialogElement>()

onMounted(() => {
  if (dialog.value?.showModal) dialog.value.showModal()
  else dialog.value?.setAttribute('open', '')
})
onBeforeUnmount(() => {
  if (dialog.value?.open) dialog.value.close?.()
})

function keep() {
  if (!props.busy) emit('keep')
}
</script>

<template>
  <dialog
    ref="dialog" :class="$style.dialog" aria-labelledby="remove-download-title"
    aria-describedby="remove-download-description" @cancel.prevent="keep"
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
  </dialog>
</template>

<style module lang="scss">
.dialog {
  inline-size: min(28rem, calc(100% - 2rem));
  padding: var(--space-lg);
  border: var(--border-width) solid var(--color-panel-border);
  border-radius: var(--radius-panel);
  background: var(--color-elevated);
  color: var(--color-text-primary);
  box-shadow: var(--panel-shadow);
}

.dialog::backdrop {
  background: rgb(0 0 0 / 55%);
}

.dialog h2 {
  margin-block: 0 var(--space-sm);
  font-size: 1.125rem;
}

.dialog p {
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
