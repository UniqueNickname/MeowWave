<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import { onMounted, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { crawloraKey } from '../../../shared/platform/downloads'
import { UiButton, UiField, UiPanel } from '../../../shared/ui'

const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const configured = ref<boolean | null>(null)
const key = ref('')
const busy = ref(false)
const failed = ref(false)

async function update(value?: string) {
  if (busy.value) return
  busy.value = true
  failed.value = false
  try {
    configured.value = await crawloraKey(value)
    key.value = ''
  } catch {
    failed.value = true
  } finally {
    busy.value = false
  }
}

onMounted(() => { void update() })
</script>

<template>
  <UiPanel v-if="configured !== null || failed" :class="$style.panel">
    <h2>{{ t('crawloraSettings') }}</h2>
    <p>{{ t('crawloraDescription') }}</p>
    <p v-if="configured !== null" role="status">{{ t(configured ? 'crawloraKeySaved' : 'crawloraKeyNotSaved') }}</p>
    <form :class="$style.form" @submit.prevent="key.trim() && update(key.trim())">
      <UiField id="crawlora-api-key" v-model="key" type="password" autocomplete="off" :label="t('crawloraKey')" :disabled="busy" :max-length="4096" />
      <div :class="$style.actions">
        <UiButton type="submit" variant="primary" :disabled="busy || !key.trim()">{{ t('crawloraSave') }}</UiButton>
        <UiButton v-if="configured" type="button" :disabled="busy" @click="update('')">{{ t('crawloraRemove') }}</UiButton>
      </div>
    </form>
    <p v-if="failed" role="alert">{{ t('crawloraSettingsFailed') }}</p>
  </UiPanel>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.panel, .form {
  display: grid;
  gap: var(--space-md);
}

.panel {
  margin-block-start: var(--space-md);
}

.panel h2 {
  margin: 0;

  @include type.text-style(section);
}

.panel p {
  margin: 0;
  color: var(--color-text-secondary);
}

.actions {
  display: flex;
  flex-wrap: wrap;
  gap: var(--space-sm);
}
</style>
