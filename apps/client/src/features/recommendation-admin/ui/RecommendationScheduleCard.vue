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
const zone = computed(() => rule.value.timezone.trim() || props.timezone)
function date(value: string | null | undefined) {
  if (!value) return t('recAdmin.noRun')
  try {
    return new Intl.DateTimeFormat(locale.value, { dateStyle: 'short', timeStyle: 'short', timeZone: zone.value }).format(new Date(value))
  } catch {
    return new Intl.DateTimeFormat(locale.value, { dateStyle: 'short', timeStyle: 'short', timeZone: 'UTC' }).format(new Date(value))
  }
}
</script>

<template>
  <UiPanel :class="$style.card">
    <div :class="$style.title">
      <h3>{{ t(`recAdmin.rule.${rule.kind}`) }}</h3>
      <UiSwitch
        :id="`rec-enabled-${rule.kind}`" v-model="rule.enabled" :disabled="disabled"
        :label="t('recAdmin.automaticFor', { name: t(`recAdmin.rule.${rule.kind}`) })"
      />
    </div>
    <div :class="$style.grid">
      <UiField :id="`rec-time-${rule.kind}`" v-model="rule.local_time" :max-length="5" :label="inheritsTime && !rule.local_time ? t('recAdmin.inheritedTime', { time: serverTime }) : t('recAdmin.localTime')" :disabled="disabled" />
      <UiField :id="`rec-days-${rule.kind}`" v-model="rule.interval_days" :max-length="2" :label="t('recAdmin.interval')" :disabled="disabled" />
    </div>
    <UiField :id="`rec-zone-${rule.kind}`" v-model="rule.timezone" :max-length="64" :label="t('recAdmin.zone', { zone: timezone })" :disabled="disabled" />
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
  gap: var(--space-sm);
}

.title {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: var(--space-sm);
}

.title h3 {
  margin: 0;

  @include type.text-style(body);
}

.grid {
  display: grid;
  gap: var(--space-sm);
  grid-template-columns: repeat(auto-fit, minmax(min(100%, 8rem), 1fr));
}

.timing {
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  gap: var(--space-sm);
  margin: 0;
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
