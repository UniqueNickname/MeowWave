<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type {RuntimeInfo} from '../../../shared/platform';
import { onMounted, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { getNativeRuntime  } from '../../../shared/platform'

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
  <div :class="$style.runtime">
    <h2 id="runtime-heading">
      {{ t('runtime') }}
    </h2>
    <div aria-live="polite">
      <dl v-if="runtime">
        <dt>{{ t('platform') }}</dt>
        <dd>{{ runtime.platform }}</dd>
        <dt>{{ t('architecture') }}</dt>
        <dd>{{ runtime.architecture }}</dd>
        <dt>{{ t('version') }}</dt>
        <dd>{{ runtime.version }}</dd>
      </dl>
      <p v-else-if="unavailable">
        {{ t('runtimeUnavailable') }}
      </p>
      <p v-else-if="runtime === null">
        {{ t('runtimeBrowser') }}
      </p>
      <p v-else>
        {{ t('runtimeLoading') }}
      </p>
    </div>
  </div>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

:where(.runtime) h2 {
  margin-block: 0 var(--space-md);

  @include type.text-style(section);
}

:where(.runtime) dl {
  display: grid;
  grid-template-columns: minmax(0, 1fr) auto;
  gap: var(--space-sm) var(--space-md);
}

:where(.runtime) dl,
:where(.runtime) dd,
:where(.runtime) p {
  margin: 0;
}

:where(.runtime) dt,
:where(.runtime) p {
  color: var(--color-text-secondary);
}
</style>
