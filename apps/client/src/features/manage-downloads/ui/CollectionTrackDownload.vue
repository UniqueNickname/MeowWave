<script setup lang="ts">
import TrackDownloadButton from './TrackDownloadButton.vue'

defineProps<{
  title: string
  state?: { downloaded?: boolean; pending?: boolean; disabled?: boolean }
}>()
defineEmits<{ download: [] }>()
</script>

<template>
  <TrackDownloadButton
    v-if="state" compact :title="title"
    :downloaded="state.downloaded" :downloading="state.pending" :disabled="state.disabled"
    @download="$emit('download')"
  />
</template>
