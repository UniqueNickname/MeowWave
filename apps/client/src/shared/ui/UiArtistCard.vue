<script setup lang="ts">
import UiMediaCard from './UiMediaCard.vue'

withDefaults(defineProps<{ title: string; subtitle?: string; multilineSubtitle?: boolean; artwork?: string | null; interactive?: boolean; disabled?: boolean; playLabel?: string }>(), { interactive: true })
defineEmits<{ open: []; play: [] }>()
</script>

<template>
  <UiMediaCard v-bind="$props" shape="circle" @open="$emit('open')" @play="$emit('play')">
    <template v-if="$slots.fallback" #fallback>
      <slot name="fallback" />
    </template>
  </UiMediaCard>
</template>
