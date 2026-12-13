<script setup lang="ts">
import { Toaster } from 'vue-sonner'
import 'vue-sonner/style.css'
</script>

<template>
  <Toaster
    position="top-right" close-button :duration="3500" :visible-toasts="3"
    :toast-options="{ style: { background: 'var(--color-elevated)', color: 'var(--color-text-primary)', borderColor: 'var(--color-border)' } }"
  />
</template>

<style lang="scss">
@use '../styles/typography' as type;

[data-sonner-toaster] [data-sonner-toast] {
  @include type.text-family-ui;
}
</style>
