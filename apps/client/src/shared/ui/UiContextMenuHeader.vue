<script setup lang="ts">
import { Disc3, UserRound, X } from '@lucide/vue'
import { ref, watch } from 'vue'
import UiIconButton from './UiIconButton.vue'

const props = defineProps<{ title: string; subtitle?: string; artwork?: string; circle?: boolean; closeLabel: string; disabled?: boolean }>()
defineEmits<{ close: [] }>()
const failed = ref(false)
watch(() => props.artwork, () => { failed.value = false })
</script>

<template>
  <header data-context-menu-header :class="$style.header">
    <span :class="[$style.artwork, { [$style.circle]: circle }]">
      <img v-if="artwork && !failed" :src="artwork" alt="" @error="failed = true">
      <component :is="circle ? UserRound : Disc3" v-else :size="22" aria-hidden="true" />
    </span>
    <span :class="$style.details">
      <strong :title="title">{{ title }}</strong>
      <span v-if="subtitle" :title="subtitle">{{ subtitle }}</span>
    </span>
    <UiIconButton :label="closeLabel" :disabled="disabled" @click="$emit('close')">
      <X :size="20" aria-hidden="true" />
    </UiIconButton>
  </header>
</template>

<style module lang="scss">
@use '../styles/typography' as type;

.header {
  display: flex;
  align-items: center;
  gap: 14px;
  min-block-size: 58px;
  margin: 0 8px 5px;
  padding: 5px 8px 8px 2px;
  border-block-end: 1px solid var(--glass-border);
}

.artwork {
  display: grid;
  flex: none;
  place-items: center;
  inline-size: 44px;
  block-size: 44px;
  overflow: hidden;
  border-radius: 10px;
  background: var(--color-field);
  color: var(--color-text-secondary);
}

.artwork.circle {
  border-radius: 50%;
}

.artwork img {
  inline-size: 100%;
  block-size: 100%;
  object-fit: cover;
}

.details {
  display: grid;
  flex: 1;
  gap: 2px;
  min-inline-size: 0;
}

.details strong {
  @include type.text-style(lead);
}

.details span {
  color: var(--color-text-secondary);

  @include type.text-style(secondary);
}

.details strong, .details span {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
</style>
