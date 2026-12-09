<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import { onMounted, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { readAutoDownloadPolicy, setAutoDownloadPolicy } from '../../../shared/platform/downloads'
import { UiButton, UiPanel } from '../../../shared/ui'

const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const available = ref(false)
const enabled = ref(false)
const budget = ref(5)
const reserve = ref(256)
const busy = ref(false)
const status = ref<keyof Messages>()
const gib = 1024 ** 3
const mib = 1024 ** 2

onMounted(async () => {
  try {
    const policy = await readAutoDownloadPolicy()
    if (!policy) return
    enabled.value = policy.enabled
    budget.value = policy.max_managed_bytes / gib
    reserve.value = policy.reserve_free_bytes / mib
    available.value = true
  } catch {
    // No native download runtime or active local profile.
  }
})

async function save() {
  if (busy.value || !Number.isFinite(budget.value) || !Number.isFinite(reserve.value)
    || budget.value < 0 || budget.value > 1024 || reserve.value < 0 || reserve.value > 1048576) return
  busy.value = true
  try {
    await setAutoDownloadPolicy({ enabled: enabled.value, max_managed_bytes: Math.round(budget.value * gib), reserve_free_bytes: Math.round(reserve.value * mib) })
    status.value = 'autoDownloadSaved'
  } catch {
    status.value = 'autoDownloadFailed'
  } finally {
    busy.value = false
  }
}
</script>

<template>
  <UiPanel v-if="available" aria-labelledby="auto-download-heading">
    <h2 id="auto-download-heading">{{ t('autoDownloadTitle') }}</h2>
    <form :class="$style.form" @submit.prevent="save">
      <label><input v-model="enabled" type="checkbox" :disabled="busy"> {{ t('autoDownloadEnabled') }}</label>
      <label>{{ t('autoDownloadBudget') }} <input v-model.number="budget" type="number" min="0" max="1024" step="0.25" required :disabled="busy"></label>
      <label>{{ t('autoDownloadReserve') }} <input v-model.number="reserve" type="number" min="0" max="1048576" step="1" required :disabled="busy"></label>
      <UiButton type="submit" :disabled="busy">{{ t('playlistSave') }}</UiButton>
      <p v-if="status" role="status">{{ t(status) }}</p>
    </form>
  </UiPanel>
</template>

<style module lang="scss">
.form {
  display: grid;
  gap: var(--space-md);
}

.form label {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--space-sm);
}

.form input[type='number'] {
  min-inline-size: 0;
  inline-size: 8rem;
  padding: var(--space-sm);
  border: 1px solid var(--color-border);
  border-radius: var(--radius-control);
  color: var(--color-text-primary);
  background: var(--color-field);
  font: inherit;
}
</style>
