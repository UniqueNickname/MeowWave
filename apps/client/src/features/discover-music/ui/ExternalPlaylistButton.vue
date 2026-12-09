<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { ExternalTrack } from '../../../shared/platform'
import { FolderPlus } from '@lucide/vue'
import { ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { requestExternalPlaylist } from '../../../shared/platform/music'
import { UiButton } from '../../../shared/ui'

const props = defineProps<{ track: ExternalTrack; playlists: { id: string; title: string }[] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const choosing = ref(false)
const playlist = ref('')
const busy = ref(false)
const status = ref<keyof Messages>()
let retry: { playlist: string; id: string } | undefined

function choose() {
  playlist.value = props.playlists[0]?.id ?? ''
  choosing.value = !choosing.value
  status.value = undefined
}

async function add() {
  if (!playlist.value || busy.value) return
  if (retry?.playlist !== playlist.value) retry = { playlist: playlist.value, id: crypto.randomUUID() }
  busy.value = true
  try {
    await requestExternalPlaylist(props.track, playlist.value, retry.id)
    choosing.value = false
    retry = undefined
    status.value = 'externalActionQueued'
  } catch {
    status.value = 'playlistAddError'
  } finally {
    busy.value = false
  }
}
</script>

<template>
  <div :class="$style.action">
    <UiButton variant="ghost" :aria-label="t('playlistAddTrack', { title: track.title })" :aria-expanded="choosing" :disabled="busy" @click="choose">
      <FolderPlus :size="18" aria-hidden="true" />
    </UiButton>
    <form v-if="choosing" :class="$style.form" @submit.prevent="add">
      <select v-model="playlist" :aria-label="t('playlistAddTrack', { title: track.title })" :disabled="busy">
        <option v-for="item in playlists" :key="item.id" :value="item.id">{{ item.title }}</option>
      </select>
      <UiButton type="submit" :disabled="busy || !playlist">{{ t('playlistAdd') }}</UiButton>
    </form>
    <small v-if="status" role="status">{{ t(status) }}</small>
  </div>
</template>

<style module lang="scss">
.action, .form {
  display: grid;
  gap: var(--space-xs);
}

.form select {
  max-inline-size: 12rem;
  min-block-size: var(--control-size);
  border: 1px solid var(--color-border);
  border-radius: var(--radius-control);
  background: var(--color-field);
  color: var(--color-text-primary);
  font: inherit;
}
</style>
