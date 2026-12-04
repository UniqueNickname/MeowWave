<script setup lang="ts">
import type { Theme } from '../../../shared/theme'
import { PreferencesPanel } from '../../../widgets/preferences-panel'

const theme = defineModel<Theme>({ required: true })
</script>

<template>
  <PreferencesPanel v-model="theme" />
</template>
