<script setup lang="ts">
import type { AppLocale, Messages } from '../i18n'
import { useI18n } from 'vue-i18n'
import UiMediaCardSkeleton from './UiMediaCardSkeleton.vue'
import UiMediaGrid from './UiMediaGrid.vue'

withDefaults(defineProps<{ title: string; cards?: number; shape?: 'square' | 'circle' }>(), { cards: 8, shape: 'square' })
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
</script>

<template>
  <div role="status" :aria-label="t('loadingContent')" data-media-grid-skeleton :class="$style.loading">
    <UiMediaGrid :title="title">
      <UiMediaCardSkeleton v-for="index in cards" :key="index" :shape="shape" />
    </UiMediaGrid>
  </div>
</template>

<style module lang="scss">
.loading {
  pointer-events: none;
}

</style>
