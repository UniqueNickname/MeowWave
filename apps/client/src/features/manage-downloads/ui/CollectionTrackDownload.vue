<script setup lang="ts">
import type { DownloadFileDetails } from '../../../shared/platform/downloads'
import TrackDownloadButton from './TrackDownloadButton.vue'

defineProps<{
  title: string
  recordingId?: string
  state?: { downloaded?: boolean; pending?: boolean; disabled?: boolean; readOnly?: boolean; audio?: DownloadFileDetails['audio'] }
}>()
defineEmits<{ download: [] }>()
</script>

<template>
  <TrackDownloadButton
    v-if="state" row compact :title="title" :recording-id="recordingId" :audio="state.audio"
    :downloaded="state.downloaded" :downloading="state.pending" :disabled="state.disabled" :manage-disabled="state.readOnly"
    @download="$emit('download')"
  />
</template>
