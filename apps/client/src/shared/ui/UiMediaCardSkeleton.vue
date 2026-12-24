<script setup lang="ts">
import UiMediaCard from './UiMediaCard.vue'
import UiSkeleton from './UiSkeleton.vue'

withDefaults(defineProps<{ shape?: 'square' | 'circle' }>(), { shape: 'square' })
</script>

<template>
  <UiMediaCard title="" :shape="shape" :interactive="false" artwork-loading aria-hidden="true">
    <template #fallback>
      <UiSkeleton :shape="shape" fill-artwork />
    </template>
    <template #title>
      <UiSkeleton :class="[$style.line, $style.title]" />
    </template>
    <template #subtitle>
      <UiSkeleton :class="[$style.line, $style.subtitle]" />
    </template>
  </UiMediaCard>
</template>

<style module lang="scss">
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
