<script setup lang="ts">
import { StorageAdminPanel } from '../../../features/manage-storage'

defineEmits<{ expired: [] }>()
</script>

<template>
  <StorageAdminPanel @expired="$emit('expired')" />
</template>
