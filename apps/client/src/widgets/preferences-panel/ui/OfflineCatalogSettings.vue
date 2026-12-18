<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { DeviceCatalogStatus } from '../../../shared/platform'
import { computed, onMounted, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { changeDeviceCatalog, getNativeRuntime, readDeviceCatalog } from '../../../shared/platform'
import { UiButton, UiPanel } from '../../../shared/ui'

const { t, locale } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const supported = ref(false)
const status = ref<DeviceCatalogStatus>()
const busy = ref(false)
const error = ref<keyof Messages>()
const labels = {
  ready: 'deviceCatalogReady',
  disabled: 'deviceCatalogDisabled',
  unavailable: 'deviceCatalogUnavailable',
  invalid: 'deviceCatalogInvalid',
  incompatible: 'deviceCatalogIncompatible',
} as const
const size = computed(() => {
  const bytes = status.value?.bytes
  if (bytes == null) return ''
  const [divisor, unit] = bytes >= 2 ** 30 ? [2 ** 30, 'gigabyte'] : [2 ** 20, 'megabyte']
  return new Intl.NumberFormat(locale.value, { style: 'unit', unit, maximumFractionDigits: 2 }).format(bytes / divisor)
})

onMounted(async () => {
  try {
    supported.value = (await getNativeRuntime())?.platform === 'windows'
    if (supported.value) status.value = await readDeviceCatalog()
  } catch {
    error.value = 'deviceCatalogUnavailable'
  }
})

async function change(mode: 'choose' | 'disconnect' | 'restore') {
  busy.value = true
  error.value = undefined
  try {
    status.value = await changeDeviceCatalog(mode)
  } catch (reason) {
    const code = reason instanceof Error ? reason.message : reason
    error.value = code === 'CATALOG_SNAPSHOT_INVALID' ? 'deviceCatalogInvalid'
      : code === 'CATALOG_SNAPSHOT_INCOMPATIBLE' ? 'deviceCatalogIncompatible'
        : 'deviceCatalogUnavailable'
  } finally {
    busy.value = false
  }
}
</script>

<template>
  <UiPanel v-if="supported" aria-labelledby="device-catalog-heading">
    <div :class="$style.panel" :aria-busy="busy">
      <h2 id="device-catalog-heading">
        {{ t('deviceCatalogTitle') }}
      </h2>
      <p :class="$style.description">
        {{ t('deviceCatalogDescription') }}
      </p>
      <p v-if="status" role="status">
        {{ t(labels[status.state]) }}
      </p>
      <dl v-if="status?.path" :class="$style.details">
        <dt>{{ t('deviceCatalogPath') }}</dt>
        <dd>{{ status.path }}</dd>
        <template v-if="status.version !== null && status.generation">
          <dt>{{ t('deviceCatalogFormat') }}</dt>
          <dd>{{ status.version }} · {{ status.generation.slice(0, 12) }} · {{ size }}</dd>
        </template>
      </dl>
      <p v-if="error" role="alert">
        {{ t(error) }}
      </p>
      <div :class="$style.actions">
        <UiButton :disabled="busy" @click="change('choose')">
          {{ t('deviceCatalogChoose') }}
        </UiButton>
        <UiButton v-if="status?.path" variant="ghost" :disabled="busy" @click="change('disconnect')">
          {{ t('deviceCatalogDisconnect') }}
        </UiButton>
        <UiButton v-if="status?.can_restore" variant="ghost" :disabled="busy" @click="change('restore')">
          {{ t('deviceCatalogRestore') }}
        </UiButton>
      </div>
    </div>
  </UiPanel>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.panel {
  display: grid;
  gap: var(--space-sm);
}

.panel h2 {
  @include type.text-style(section);
}

.panel h2,
.panel p,
.details,
.details dd {
  margin: 0;
}

.description,
.details dt {
  color: var(--color-text-secondary);
}

.details {
  display: grid;
  gap: var(--space-xs);
  overflow-wrap: anywhere;
}

.actions {
  display: flex;
  flex-wrap: wrap;
  gap: var(--space-xs);
  justify-content: flex-start;
}
</style>
