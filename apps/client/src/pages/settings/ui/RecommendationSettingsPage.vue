<script setup lang="ts">
import { RecommendationAdminSettings } from '../../../features/recommendation-admin'

defineEmits<{ expired: [] }>()
</script>

<template>
  <RecommendationAdminSettings @expired="$emit('expired')" />
</template>
