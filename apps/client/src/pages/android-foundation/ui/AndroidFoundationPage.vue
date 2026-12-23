<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { RuntimeInfo } from '../../../shared/platform'
import { onMounted, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import defaultBackground from '../../../shared/background/assets/ambient-aurora.png'
import { getNativeRuntime } from '../../../shared/platform'
import { BrandMark, UiAmbientBackground, UiButton, UiPanel } from '../../../shared/ui'

const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const runtime = ref<RuntimeInfo | null>()
const checking = ref(false)

async function checkRuntime() {
  checking.value = true
  runtime.value = undefined
  try {
    const result = await getNativeRuntime()
    runtime.value = result?.platform === 'android' ? result : null
  } catch {
    runtime.value = null
  } finally {
    checking.value = false
  }
}

onMounted(checkRuntime)
</script>

<template>
  <div :class="$style.screen">
    <UiAmbientBackground :candidates="[defaultBackground]" :default-image="defaultBackground" />
    <main :class="$style.content">
      <header :class="$style.brand">
        <BrandMark />
        <h1>MeowWave</h1>
      </header>
      <UiPanel :class="$style.panel" :aria-busy="checking">
        <h2>{{ t('androidFoundation.title') }}</h2>
        <p v-if="checking" role="status">
          {{ t('runtimeLoading') }}
        </p>
        <template v-else-if="runtime">
          <p role="status" :class="$style.success">
            {{ t('androidFoundation.ready') }}
          </p>
          <dl>
            <dt>{{ t('platform') }}</dt>
            <dd>{{ runtime.platform }}</dd>
            <dt>{{ t('architecture') }}</dt>
            <dd>{{ runtime.architecture }}</dd>
            <dt>{{ t('version') }}</dt>
            <dd>{{ runtime.version }}</dd>
          </dl>
          <p>{{ t('androidFoundation.next') }}</p>
        </template>
        <template v-else>
          <p role="alert">
            {{ t('androidFoundation.unavailable') }}
          </p>
          <UiButton @click="checkRuntime">
            {{ t('authRetry') }}
          </UiButton>
        </template>
      </UiPanel>
    </main>
  </div>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.screen {
  position: relative;
  isolation: isolate;
  min-block-size: 100vh;
  display: grid;
  place-items: center;
  padding: var(--space-lg);

  @supports (height: 100dvh) {
    min-block-size: 100dvh;
  }

  // Older system WebViews can render the variable font with broken tracking.
  @supports not (height: 100dvh) {
    --font-ui: system-ui, sans-serif;
    --font-display: system-ui, sans-serif;

    @include type.text-family-ui;
  }
}

.content {
  z-index: 1;
  inline-size: 100%;
  max-inline-size: 28rem;
}

.brand {
  display: flex;
  align-items: center;
  justify-content: center;
  gap: var(--space-sm);
  margin-block-end: var(--space-xl);

  @include type.text-style(title);
}

.brand h1 {
  margin: 0;

  @include type.text-style(title);
}

.panel {
  display: grid;
  gap: var(--space-md);
}

.panel h2,
.panel p,
.panel dl,
.panel dd {
  margin: 0;
}

.panel h2 {
  @include type.text-heading(section);
}

.panel p,
.panel dt {
  color: var(--color-text-secondary);
}

.panel dl {
  display: grid;
  grid-template-columns: minmax(0, 1fr) auto;
  gap: var(--space-sm);
}

.panel .success {
  color: var(--color-positive);
}
</style>
