<script setup lang="ts">
import { AiAdminSettings } from '../../../features/ai-admin'

const emit = defineEmits<{ expired: [] }>()
</script>

<template>
  <AiAdminSettings @expired="emit('expired')" />
</template>