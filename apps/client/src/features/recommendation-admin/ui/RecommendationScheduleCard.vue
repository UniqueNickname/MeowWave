<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { RuleDraft } from '../model/form'
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { UiField, UiPanel, UiSwitch } from '../../../shared/ui'

const props = defineProps<{
  timezone: string
  serverTime: string
  disabled: boolean
  timing?: { next_due: string | null; last_success: string | null }
}>()
const rule = defineModel<RuleDraft>({ required: true })
const { t, locale } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const inheritsTime = computed(() => rule.value.kind === 'daily_mix' || rule.value.kind === 'weekly_releases')
function date(value: string | null | undefined) {
  if (!value) return t('recAdmin.noRun')
  try {
    return new Intl.DateTimeFormat(locale.value, { dateStyle: 'short', timeStyle: 'short', timeZone: props.timezone }).format(new Date(value))
  } catch {
    return new Intl.DateTimeFormat(locale.value, { dateStyle: 'short', timeStyle: 'short', timeZone: 'UTC' }).format(new Date(value))
  }
}
</script>

<template>
  <UiPanel :class="$style.card" :aria-labelledby="`rec-title-${rule.kind}`">
    <div :class="$style.title">
      <h3 :id="`rec-title-${rule.kind}`">
        {{ t(`recAdmin.rule.${rule.kind}`) }}
      </h3>
      <div :class="$style.automatic">
        <span aria-hidden="true">{{ t('recAdmin.automatic') }}</span>
        <UiSwitch
          :id="`rec-enabled-${rule.kind}`" v-model="rule.enabled" :disabled="disabled"
          :label="t('recAdmin.automaticFor', { name: t(`recAdmin.rule.${rule.kind}`) })"
        />
      </div>
    </div>
    <div :class="$style.schedule">
      <UiField :id="`rec-time-${rule.kind}`" v-model="rule.local_time" :max-length="5" :placeholder="inheritsTime ? serverTime : undefined" :label="t('recAdmin.localTime')" :disabled="disabled" />
      <UiField :id="`rec-days-${rule.kind}`" v-model="rule.interval_days" :max-length="2" :label="t('recAdmin.interval')" :disabled="disabled" />
    </div>
    <slot />
    <dl :class="$style.timing">
      <div><dt>{{ t('recAdmin.next') }}</dt><dd>{{ rule.enabled ? date(timing?.next_due) : t('recAdmin.off') }}</dd></div>
      <div><dt>{{ t('recAdmin.last') }}</dt><dd>{{ date(timing?.last_success) }}</dd></div>
    </dl>
  </UiPanel>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.card {
  display: grid;
  align-content: start;
  gap: var(--space-md);
  border: var(--border-width) solid var(--color-border);
  border-radius: var(--radius-panel);
  background: var(--color-surface);
}

.title {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  justify-content: space-between;
  gap: var(--space-sm);
}

.title h3 {
  margin: 0;

  @include type.text-style(body);
  @include type.text-weight(semibold);
}

.automatic {
  display: flex;
  align-items: center;
  gap: var(--space-xs);
  color: var(--color-text-secondary);

  @include type.text-style(secondary);
}

.schedule, .timing {
  display: flex;
  flex-wrap: wrap;
  gap: var(--space-sm) var(--space-md);
}

.schedule {
  align-items: end;
}

.schedule > div {
  flex: 1 1 10rem;
  min-inline-size: 0;
  max-inline-size: 13rem;
}

.timing {
  margin: 0;
  padding-block-start: var(--space-sm);
  border-block-start: var(--border-width) solid var(--color-border);
}

.timing dt {
  color: var(--color-text-secondary);

  @include type.text-style(secondary);
}

.timing dd {
  margin: 0;
  overflow-wrap: anywhere;
}
</style>
