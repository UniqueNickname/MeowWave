<script setup lang="ts">
import { onMounted, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import type { AppLocale, Messages } from '../shared/i18n'
import { getNativeRuntime, type RuntimeInfo } from '../shared/platform'

const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const runtime = ref<RuntimeInfo | null>()
const unavailable = ref(false)

onMounted(async () => {
  try {
    runtime.value = await getNativeRuntime()
  } catch {
    unavailable.value = true
  }
})
</script>

<template>
  <section aria-labelledby="runtime-heading">
    <h2 id="runtime-heading">{{ t('runtime') }}</h2>
    <div aria-live="polite">
      <dl v-if="runtime">
        <dt>{{ t('platform') }}</dt>
        <dd>{{ runtime.platform }}</dd>
        <dt>{{ t('architecture') }}</dt>
        <dd>{{ runtime.architecture }}</dd>
        <dt>{{ t('version') }}</dt>
        <dd>{{ runtime.version }}</dd>
      </dl>
      <p v-else-if="unavailable">{{ t('runtimeUnavailable') }}</p>
      <p v-else-if="runtime === null">{{ t('runtimeBrowser') }}</p>
      <p v-else>{{ t('runtimeLoading') }}</p>
    </div>
  </section>
</template>

<style scoped>
h2 {
  margin-block: 0 var(--space-md);
  font-size: 1.125rem;
}

dl {
  display: grid;
  grid-template-columns: minmax(0, 1fr) auto;
  gap: var(--space-sm) var(--space-md);
}

dl,
dd,
p {
  margin: 0;
}

dt,
p {
  color: var(--color-text-secondary);
}
</style>
