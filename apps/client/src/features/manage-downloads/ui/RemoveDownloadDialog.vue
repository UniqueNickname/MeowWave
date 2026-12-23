<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import { ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { UiButton, UiModal } from '../../../shared/ui'

const props = defineProps<{ title: string; busy: boolean; operationBusy?: boolean }>()
const emit = defineEmits<{ keep: []; remove: []; upgrade: [] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const modal = ref<InstanceType<typeof UiModal>>()

function keep() {
  if (!props.busy) emit('keep')
}
</script>

<template>
  <UiModal
    ref="modal" :dismissible="!busy" aria-labelledby="remove-download-title"
    :aria-describedby="operationBusy ? 'remove-download-description manage-download-busy' : 'remove-download-description'" @close="keep"
  >
    <h2 id="remove-download-title">
      {{ t('downloadManageTitle') }}
    </h2>
    <p id="remove-download-description">
      {{ t('downloadManageDescription', { title }) }}
    </p>
    <p v-if="operationBusy" id="manage-download-busy" role="status">
      {{ t('downloadManageBusy') }}
    </p>
    <div :class="$style.actions">
      <UiButton id="keep-download" autofocus :disabled="busy" @click="modal?.dismiss()">
        {{ t('downloadKeep') }}
      </UiButton>
      <UiButton id="confirm-remove-download" :disabled="busy || operationBusy" @click="$emit('remove')">
        {{ t('downloadRemove') }}
      </UiButton>
      <UiButton id="confirm-upgrade-download" variant="primary" :disabled="busy || operationBusy" @click="$emit('upgrade')">
        {{ t('downloadUpgrade') }}
      </UiButton>
    </div>
  </UiModal>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

h2 {
  margin-block: 0 var(--space-sm);

  @include type.text-style(section);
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
