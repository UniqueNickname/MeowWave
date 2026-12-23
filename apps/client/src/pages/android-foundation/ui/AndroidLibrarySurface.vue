<script setup lang="ts">
import { useAndroidDownloads } from '../model/useAndroidDownloads'
import AndroidDownloadsPanel from './AndroidDownloadsPanel.vue'
import AndroidPlayerPanel from './AndroidPlayerPanel.vue'

defineProps<{ recordings: number, likes: number }>()
const { snapshot, error, busy, moreBusy, command, more } = useAndroidDownloads()
</script>

<template>
  <AndroidPlayerPanel :recordings="recordings" :likes="likes" :downloads="snapshot" :download="command" :download-busy="busy" />
  <AndroidDownloadsPanel :snapshot="snapshot" :error="error" :busy="busy" :more-busy="moreBusy" :command="command" :more="more" />
</template>
