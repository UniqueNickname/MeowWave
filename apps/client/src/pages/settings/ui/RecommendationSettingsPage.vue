<script setup lang="ts">
import { RecommendationAdminSettings } from '../../../features/recommendation-admin'

const emit = defineEmits<{ expired: []; openCollection: [kind: 'daily_mix' | 'weekly_releases', id: string] }>()
</script>

<template>
  <RecommendationAdminSettings @expired="emit('expired')" @open-collection="(kind, id) => emit('openCollection', kind, id)" />
</template>
