<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { ExternalTrack } from '../../../shared/platform'
import { FolderPlus } from '@lucide/vue'
import { ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { requestExternalPlaylist } from '../../../shared/platform/music'
import { UiButton, UiMediaPicker, UiModal } from '../../../shared/ui'

const props = defineProps<{ track: ExternalTrack; playlists: { id: string; title: string; subtitle?: string; artwork?: string | null }[] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const modal = ref<InstanceType<typeof UiModal>>()
const choosing = ref(false)
const playlist = ref('')
const busy = ref(false)
const status = ref<keyof Messages>()
let retry: { playlist: string; id: string } | undefined

function choose() {
  playlist.value = ''
  choosing.value = !choosing.value
  status.value = undefined
}

async function add() {
  if (!props.playlists.some(item => item.id === playlist.value) || busy.value) return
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
    <UiModal ref="modal" :open="choosing" :dismissible="!busy" size="wide" :aria-label="t('trackAddPlaylist')" @close="choosing = false">
      <UiMediaPicker
        v-model="playlist" :title="t('playlistAddTrack', { title: track.title })" :items="playlists"
        :submit-label="t('playlistAdd')" :cancel-label="t('playlistCancel')" :empty-label="t('playlistPickerEmpty')"
        :busy="busy" :error="status === 'playlistAddError' ? t(status) : undefined"
        @submit="add" @cancel="modal?.dismiss()"
      />
    </UiModal>
    <small v-if="status === 'externalActionQueued'" role="status">{{ t(status) }}</small>
  </div>
</template>

<style module lang="scss">
.action {
  display: grid;
  gap: var(--space-xs);
}
</style>
