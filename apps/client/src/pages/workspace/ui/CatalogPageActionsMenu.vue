<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import { Ban, Disc3, ImagePlus, Music2, Radio, UserRoundPen } from '@lucide/vue'
import { computed, onScopeDispose, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { readArtistFeedback, setArtistFeedback } from '../../../shared/platform/recommendations'
import { notify, UiDropdownMenu } from '../../../shared/ui'

const props = defineProps<{
  title: string
  artistId?: string
  discovery?: boolean
  offline?: boolean
  radio?: boolean
  busy?: boolean
  artwork?: boolean
  createRecording?: boolean
  editAlbum?: boolean
  editArtist?: boolean
}>()
const emit = defineEmits<{ radio: []; artwork: []; artist: []; album: []; recording: [] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const state = ref<{ active: boolean; cached?: boolean }>()
const updating = ref(false)
let generation = 0
onScopeDispose(() => { generation++ })

async function read() {
  const request = ++generation
  state.value = undefined
  if (!props.artistId) return
  try {
    const value = await readArtistFeedback(props.artistId)
    if (request === generation) state.value = value
  } catch {
    if (request === generation) state.value = undefined
  }
}

async function toggle() {
  if (!props.artistId || !state.value || state.value.cached || props.offline || updating.value) return
  const request = generation
  const active = !state.value.active
  updating.value = true
  try {
    await setArtistFeedback(props.artistId, Boolean(props.discovery), active)
    if (request === generation) state.value = { active }
  } catch {
    if (request === generation) notify.error(t('likeSaveFailed'))
  } finally {
    updating.value = false
  }
}

const actions = computed(() => [
  ...(props.radio ? [{ id: 'radio', label: t('recommendationOpenRadio'), disabled: props.busy }] : []),
  ...(props.artistId ? [{
    id: 'recommendations', label: t(state.value?.active ? 'artistUndoDislike' : 'artistDislike'),
    disabled: !state.value || state.value.cached || props.offline || updating.value,
  }] : []),
  ...(props.editArtist ? [{ id: 'artist', label: t('artistEditor.edit') }] : []),
  ...(props.createRecording ? [{ id: 'recording', label: t('recordingEditor.create') }] : []),
  ...(props.editAlbum ? [{ id: 'album', label: t('albumEditor.edit') }] : []),
  ...(props.artwork ? [{ id: 'artwork', label: t('catalogArtworkAdmin.edit') }] : []),
])
const icons = { radio: Radio, recommendations: Ban, artwork: ImagePlus, artist: UserRoundPen, album: Disc3, recording: Music2 }

function select(id: string) {
  if (id === 'radio') emit('radio')
  else if (id === 'recommendations') void toggle()
  else if (id === 'artwork') emit('artwork')
  else if (id === 'artist') emit('artist')
  else if (id === 'album') emit('album')
  else if (id === 'recording') emit('recording')
}

watch(() => [props.artistId, props.discovery, props.offline], () => { void read() }, { immediate: true })
</script>

<template>
  <UiDropdownMenu
    v-if="actions.length" full-size align-start :label="t('trackActions', { title })"
    :actions="actions" @select="select"
  >
    <template #action="{ action }">
      <component :is="icons[action.id as keyof typeof icons]" :size="18" aria-hidden="true" />
      {{ action.label }}
    </template>
  </UiDropdownMenu>
</template>
