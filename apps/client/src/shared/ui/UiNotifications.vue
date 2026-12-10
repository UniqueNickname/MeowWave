<script setup lang="ts">
import { Toaster } from 'vue-sonner'
import 'vue-sonner/style.css'
</script>

<template>
  <Toaster
    position="top-right" close-button :duration="3500" :visible-toasts="3"
    :toast-options="{ style: { background: 'var(--color-elevated)', color: 'var(--color-text-primary)', borderColor: 'var(--color-border)', fontFamily: 'var(--font-ui)' } }"
  />
</template>
