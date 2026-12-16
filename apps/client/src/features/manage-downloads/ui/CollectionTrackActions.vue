<script setup lang="ts">
import type { TrackMenuTarget } from '../../../entities/playback-queue'
import { TrackMenuButton } from '../../../entities/playback-queue'
import TrackDownloadButton from './TrackDownloadButton.vue'

defineProps<{
  target: TrackMenuTarget
  download?: { downloaded?: boolean; pending?: boolean; disabled?: boolean }
}>()
defineEmits<{ download: [] }>()
</script>

<template>
  <TrackDownloadButton
    v-if="download" compact :title="target.title"
    :downloaded="download.downloaded" :downloading="download.pending" :disabled="download.disabled"
    @download="$emit('download')"
  />
  <TrackMenuButton :target="target" />
</template>
