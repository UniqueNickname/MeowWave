<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { SourceSettingsRow, SourceSettingsSnapshot } from '../../../shared/platform'
import { AudioLines, Radio } from '@lucide/vue'
import { useI18n } from 'vue-i18n'
import { UiButton, UiDisclosure } from '../../../shared/ui'

defineProps<{
  row: SourceSettingsRow
  observations: SourceSettingsSnapshot['observed_domains']
  checking: boolean
  disabled: boolean
  canCheck: boolean
  checkError?: string
}>()
defineEmits<{ check: [] }>()

const { t, locale } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })

function date(seconds: number) {
  return new Date(seconds * 1000).toLocaleString(locale.value)
}
</script>

<template>
  <article :class="$style.card">
    <header :class="$style.header">
      <span :class="$style.icon" aria-hidden="true"><AudioLines :size="20" /></span>
      <div>
        <h3>{{ t(`sources.names.${row.definition.display_key}`) }}</h3>
        <p>{{ t(row.definition.default_automatic ? 'sources.automatic' : row.definition.source ? 'sources.existingOnly' : 'sources.manualOnly') }}</p>
      </div>
    </header>
    <p v-if="row.definition.id === 'flacora'" :class="$style.warning">
      {{ t('sources.flacoraSetup') }}
    </p>
    <p v-if="row.definition.id === 'monochrome'" :class="$style.warning">
      {{ t('sources.monochromeSetup') }}
    </p>
    <p v-if="!row.check_supported && row.last_search_error" :class="$style.warning">
      {{ t('sources.lastError', { reason: t(`sources.errors.${row.last_search_error}`) }) }}
    </p>
    <div v-if="row.check_supported" :class="$style.diagnostics">
      <div role="status" :class="$style['check-status']">
        <strong>{{ t(row.last_check ? `sources.probe.${row.last_check.state}` : 'sources.notChecked') }}</strong>
        <span v-if="row.last_check">{{ date(row.last_check.checked_at_unix_seconds) }}</span>
        <span v-else>{{ t(canCheck ? 'sources.checkNote' : 'sources.checkDisabled') }}</span>
      </div>
      <UiButton :id="`source-check-${row.definition.id}`" variant="ghost" :disabled="disabled || !canCheck" @click="$emit('check')">
        <Radio :size="16" aria-hidden="true" />
        {{ checking ? t('sources.checking') : t('sources.check') }}
      </UiButton>
      <p v-if="checkError" :class="$style.error" role="alert">
        {{ checkError }}
      </p>
      <p v-if="row.last_search_error" :class="$style.warning">
        {{ t('sources.lastError', { reason: t(`sources.errors.${row.last_search_error}`) }) }}
      </p>
    </div>
    <UiDisclosure :label="t('sources.platformSupport')" compact>
      <p>{{ t('sources.runtime', { value: t(`sources.runtimes.${row.definition.runtime}`) }) }}</p>
      <dl :class="$style.capabilities">
        <template v-for="platform in (['windows', 'storage', 'android'] as const)" :key="platform">
          <dt>{{ t(`sources.platforms.${platform}`) }}</dt>
          <dd>{{ row.definition[platform].map(capability => t(`sources.roles.${capability}`)).join(', ') || t('sources.unsupported') }}</dd>
        </template>
      </dl>
    </UiDisclosure>
    <UiDisclosure :label="t('sources.domains')" compact>
      <section :class="$style.domains">
        <h4>{{ t('sources.declared') }}</h4>
        <p>{{ t('sources.declaredNote') }}</p>
        <ul v-if="row.definition.declared_domains.length">
          <li v-for="domain in row.definition.declared_domains" :key="`${domain.pattern}:${domain.role}`">
            <code>{{ domain.pattern }}</code> · {{ t(`sources.roles.${domain.role}`) }} · {{ t(`sources.admission.${domain.admission}`) }}
          </li>
        </ul>
        <p v-else>
          {{ t('sources.noDomains') }}
        </p>
      </section>
      <section :class="$style.domains">
        <h4>{{ t('sources.observed') }}</h4>
        <p>{{ t(`sources.coverage.${row.definition.observation_coverage}`) }}</p>
        <ul v-if="observations.length">
          <li v-for="domain in observations" :key="`${domain.hostname}:${domain.role}`">
            <code>{{ domain.hostname }}</code> · {{ t(`sources.roles.${domain.role}`) }} · {{ date(domain.observed_at_unix_seconds) }}
          </li>
        </ul>
        <p v-else>
          {{ t('sources.noObservation') }}
        </p>
      </section>
    </UiDisclosure>
  </article>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.card,
.domains {
  display: grid;
  gap: var(--space-xs);
  min-inline-size: 0;
}

.card {
  align-content: start;
  gap: var(--space-sm);
  padding: var(--space-md);
  border: var(--border-width) solid var(--color-border);
  border-radius: var(--radius-control);
  background: var(--color-surface);
  overflow-wrap: anywhere;
}

.card :is(h3, h4, p, dl, ul, dd) {
  margin: 0;
}

.card h3 {
  @include type.text-style(section);
}

.card p,
.card dd,
.card li,
.check-status span {
  @include type.text-style(secondary);

  color: var(--color-text-secondary);
}

.header,
.diagnostics {
  display: flex;
  align-items: flex-start;
  gap: var(--space-sm);
}

.diagnostics {
  flex-wrap: wrap;
  align-items: center;
  padding-block: var(--space-xs);
}

.icon {
  display: grid;
  flex: none;
  place-items: center;
  inline-size: var(--control-size);
  block-size: var(--control-size);
  border-radius: var(--radius-control);
  background: var(--color-field);
  color: var(--color-accent);
}

.check-status {
  display: grid;
  flex: 1 1 11rem;
  gap: var(--space-xs);
}

.card .error {
  flex-basis: 100%;
  color: var(--color-error);
}

.card .warning {
  flex-basis: 100%;
  color: var(--color-warning);
}

.capabilities {
  display: grid;
  grid-template-columns: minmax(0, 1fr) minmax(0, 1.4fr);
  gap: var(--space-xs) var(--space-sm);
}

.domains ul {
  padding-inline-start: var(--space-md);
}

@media (width > 46rem) {
  :global(:root[data-ambient-desktop]) .card {
    padding: 20px 23px;
    gap: 12px;
    min-block-size: 476px;
    border-radius: 24px;
    background: var(--ag-field-fill);
  }

  :global(:root[data-ambient-desktop]) .card .icon {
    display: none;
  }

  :global(:root[data-ambient-desktop]) .card .diagnostics {
    align-items: flex-start;
    flex-direction: column;
  }

  :global(:root[data-ambient-desktop]) .card .check-status {
    flex: 0;
  }
}
</style>
