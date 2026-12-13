<script setup lang="ts">
import type { AppLocale, Messages } from '../i18n'
import { Play, Shuffle } from '@lucide/vue'
import { useI18n } from 'vue-i18n'
import UiIconButton from './UiIconButton.vue'

defineProps<{ playable?: boolean; busy?: boolean }>()
defineEmits<{ play: [shuffle: boolean] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
</script>

<template>
  <div data-collection-actions :class="$style.actions">
    <UiIconButton v-if="playable" variant="primary" :class="$style.play" :label="t('collectionPlay')" :disabled="busy" @click="$emit('play', false)">
      <Play :size="22" aria-hidden="true" />
    </UiIconButton>
    <UiIconButton v-if="playable" :label="t('collectionShuffle')" :disabled="busy" @click="$emit('play', true)">
      <Shuffle :size="20" aria-hidden="true" />
    </UiIconButton>
    <slot />
  </div>
</template>

<style module lang="scss">
.actions {
  display: flex;
  align-items: center;
  flex-wrap: wrap;
  gap: var(--space-sm);
  padding-block: var(--space-xs) var(--space-md);
}

.play {
  inline-size: 3rem;
  block-size: 3rem;
}

.play svg {
  fill: currentcolor;
}
</style>
