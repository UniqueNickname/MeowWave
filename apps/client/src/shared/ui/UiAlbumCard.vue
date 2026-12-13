<script setup lang="ts">
import UiMediaCard from './UiMediaCard.vue'

withDefaults(defineProps<{ title: string; subtitle?: string; artwork?: string | null; interactive?: boolean; disabled?: boolean; playLabel?: string; pressed?: boolean; fallbackGradient?: boolean; downloadStatus?: { state: 'complete' | 'partial'; label: string } }>(), { interactive: true, pressed: undefined })
defineEmits<{ open: []; play: [] }>()
</script>

<template>
  <UiMediaCard v-bind="$props" shape="square" @open="$emit('open')" @play="$emit('play')">
    <template v-if="$slots.fallback" #fallback><slot name="fallback" /></template>
  </UiMediaCard>
</template>
