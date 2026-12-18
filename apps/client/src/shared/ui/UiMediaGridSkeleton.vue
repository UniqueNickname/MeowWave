<script setup lang="ts">
import type { AppLocale, Messages } from '../i18n'
import { useI18n } from 'vue-i18n'
import UiMediaCard from './UiMediaCard.vue'
import UiMediaGrid from './UiMediaGrid.vue'
import UiSkeleton from './UiSkeleton.vue'

withDefaults(defineProps<{ title: string; cards?: number; shape?: 'square' | 'circle' }>(), { cards: 8, shape: 'square' })
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
</script>

<template>
  <div role="status" :aria-label="t('loadingContent')" data-media-grid-skeleton :class="$style.loading">
    <UiMediaGrid :title="title">
      <UiMediaCard v-for="index in cards" :key="index" title="" :shape="shape" :interactive="false" aria-hidden="true">
        <template #fallback>
          <UiSkeleton :shape="shape" />
        </template>
        <template #title>
          <UiSkeleton :class="[$style.line, $style.title]" />
        </template>
        <template #subtitle>
          <UiSkeleton :class="[$style.line, $style.subtitle]" />
        </template>
      </UiMediaCard>
    </UiMediaGrid>
  </div>
</template>

<style module lang="scss">
.loading {
  pointer-events: none;
}

.line {
  display: inline-block;
  block-size: 0.65em;
  vertical-align: middle;
}

.title {
  inline-size: 73%;
}

.subtitle {
  inline-size: 48%;
}
</style>
