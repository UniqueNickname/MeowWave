<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { RecommendationGenerationPolicy } from '../../../shared/platform'
import type { Draft } from '../model/form'
import { useI18n } from 'vue-i18n'
import { UiField } from '../../../shared/ui'
import { limits } from '../model/form'

defineProps<{ fields: readonly (keyof RecommendationGenerationPolicy)[], disabled: boolean }>()
const policy = defineModel<Draft['generation']>({ required: true })
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
</script>

<template>
  <div :class="$style.fields">
    <UiField
      v-for="key in fields" :id="`rec-policy-${key}`" :key="key" v-model="policy[key]" :disabled="disabled"
      :max-length="3" :label="`${t(`recAdmin.policy.${key}`)} (${limits[key][0]}–${limits[key][1]})`"
    />
  </div>
</template>

<style module lang="scss">
.fields {
  display: flex;
  flex-wrap: wrap;
  align-items: end;
  gap: var(--space-sm) var(--space-md);
}

.fields > div {
  flex: 1 1 10rem;
  min-inline-size: 0;
  max-inline-size: 13rem;
}
</style>
