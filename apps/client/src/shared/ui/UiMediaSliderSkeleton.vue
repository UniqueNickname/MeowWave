<script setup lang="ts">
import type { AppLocale, Messages } from '../i18n'
import { useI18n } from 'vue-i18n'
import UiMediaCardSkeleton from './UiMediaCardSkeleton.vue'
import UiMediaSlider from './UiMediaSlider.vue'

withDefaults(defineProps<{ title: string; size?: 'album' | 'artist'; cards?: number }>(), { size: 'album', cards: 8 })
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
</script>

<template>
  <div role="status" :aria-label="t('loadingContent')" :data-media-slider-skeleton="size" :class="$style.loading">
    <UiMediaSlider :title="title" :size="size" loading :previous-label="t('carouselPrevious')" :next-label="t('carouselNext')">
      <UiMediaCardSkeleton v-for="index in cards" :key="index" :shape="size === 'artist' ? 'circle' : 'square'" />
    </UiMediaSlider>
  </div>
</template>

<style module lang="scss">
.loading {
  min-inline-size: 0;
  pointer-events: none;
}
</style>
