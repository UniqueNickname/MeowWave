<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import { Check } from '@lucide/vue'
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'

const props = defineProps<{ count: number; total?: number }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const complete = computed(() => props.count === props.total)
</script>

<template>
  <span v-if="count > 0" data-album-download-status :class="[$style.badge, { [$style.complete]: complete }]" role="status">
    <Check v-if="complete" :size="14" aria-hidden="true" />
    {{ complete ? t('albumDownloadComplete') : total === undefined ? t('albumDownloadCount', { count }) : t('albumDownloadProgress', { count, total }) }}
  </span>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.badge {
  display: inline-flex;
  align-items: center;
  gap: var(--space-xs);
  max-inline-size: 100%;
  padding: var(--space-xs) var(--space-sm);
  border-radius: var(--radius-pill);
  background: var(--color-field);
  color: var(--color-text-secondary);

  @include type.text-style(compact);
  @include type.text-weight(bold);
  @include type.text-tabular;
}

.complete {
  background: var(--color-selected);
  color: var(--color-accent);
}
</style>
