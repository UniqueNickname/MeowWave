<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { CentralSourceDefinition } from '../../../shared/platform'
import { useI18n } from 'vue-i18n'
import { UiDisclosure } from '../../../shared/ui'

defineProps<{ registry: CentralSourceDefinition[] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
</script>

<template>
  <section :class="$style.details" :aria-label="t('centralSources.registry')">
    <h2>{{ t('centralSources.registry') }}</h2>
    <p>{{ t('centralSources.diagnosticsNote') }}</p>
    <UiDisclosure
      v-for="provider in registry" :key="provider.id" compact
      :label="t(`sources.names.${provider.id}`)"
    >
      <dl :class="$style.list">
        <template v-for="surface in (['server', 'windows', 'storage', 'android'] as const)" :key="surface">
          <dt>{{ t(`sources.platforms.${surface}`) }}</dt>
          <dd :class="$style.value">
            {{ provider.admissions.filter(item => item.surface === surface).map(item => t(`centralSources.operations.${item.operation}`)).join(', ') || t('sources.unsupported') }}
          </dd>
        </template>
        <dt>{{ t('sources.declared') }}</dt>
        <dd :class="$style.value">
          {{ provider.declared_domains.join(', ') || t('sources.noDomains') }}
        </dd>
      </dl>
    </UiDisclosure>
  </section>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.details {
  display: grid;
  gap: var(--space-sm);
  min-inline-size: 0;
}

.details h2 {
  @include type.text-style(section);

  margin: 0;
}

.details p {
  margin: 0;
  color: var(--color-text-secondary);
}

.list {
  display: grid;
  grid-template-columns: minmax(0, 1fr) minmax(0, 2fr);
  gap: var(--space-xs) var(--space-sm);
  overflow-wrap: anywhere;
}

.value {
  margin: 0;
  color: var(--color-text-secondary);
}
</style>
