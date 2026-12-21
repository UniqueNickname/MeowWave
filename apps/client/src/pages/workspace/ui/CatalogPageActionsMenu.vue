<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import { Ban, Copy, Disc3, Eye, ImagePlus, Music2, Pencil, Radio, UserRoundPen } from '@lucide/vue'
import { computed, onScopeDispose, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { readArtistFeedback, setArtistFeedback } from '../../../shared/platform/recommendations'
import { notify, UiButton, UiDropdownMenu, UiModal } from '../../../shared/ui'

const props = defineProps<{
  title: string
  artistId?: string
  sourceArtistId?: string
  discovery?: boolean
  offline?: boolean
  radio?: boolean
  busy?: boolean
  artwork?: boolean
  createRecording?: boolean
  editAlbum?: boolean
  editArtist?: boolean
  editReleases?: boolean
  releaseVisibility?: boolean
}>()
const emit = defineEmits<{ radio: []; artwork: []; artist: []; album: []; recording: []; releaseEdit: []; releaseVisibility: [] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const state = ref<{ active: boolean; cached?: boolean }>()
const updating = ref(false)
const sourceIdPattern = /^(?:(ne|mc|bc)-b-)?([1-9]\d{0,19})$/
const providerByPrefix = { ne: 'netease', mc: 'monochrome', bc: 'bandcamp' } as const
const sourceId = computed(() => {
  const raw = props.sourceArtistId?.match(sourceIdPattern)
  if (!raw?.[2] || BigInt(raw[2]) > 18446744073709551615n) return
  const provider = raw[1] ? providerByPrefix[raw[1] as keyof typeof providerByPrefix] : 'deezer'
  return { provider, id: raw[2] }
})
const fallback = ref<{ provider: string; id: string }>()
watch(sourceId, () => { fallback.value = undefined })

async function copySourceId() {
  const current = sourceId.value
  if (!current) return
  const shown = { provider: t(`sources.names.${current.provider}`), id: current.id }
  try {
    await navigator.clipboard.writeText(current.id)
    if (current === sourceId.value) notify.success(t('artistSourceId.copied', shown))
  } catch {
    if (current === sourceId.value) fallback.value = shown
  }
}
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
  ...(sourceId.value ? [{ id: 'copy-source-id', label: t('artistSourceId.copy') }] : []),
  ...(props.editArtist ? [{ id: 'artist', label: t('artistEditor.edit') }] : []),
  ...(props.editReleases ? [{ id: 'release-edit', label: t('releaseMergeEditMode') }] : []),
  ...(props.releaseVisibility ? [{ id: 'release-visibility', label: t('releaseVisibilityManage') }] : []),
  ...(props.createRecording ? [{ id: 'recording', label: t('recordingEditor.create') }] : []),
  ...(props.editAlbum ? [{ id: 'album', label: t('albumEditor.edit') }] : []),
  ...(props.artwork ? [{ id: 'artwork', label: t('catalogArtworkAdmin.edit') }] : []),
])
const icons = { 'release-edit': Pencil, 'release-visibility': Eye, 'copy-source-id': Copy, 'radio': Radio, recommendations: Ban, artwork: ImagePlus, artist: UserRoundPen, album: Disc3, recording: Music2 }

function select(id: string) {
  if (id === 'radio') emit('radio')
  else if (id === 'recommendations') void toggle()
  else if (id === 'copy-source-id') void copySourceId()
  else if (id === 'artwork') emit('artwork')
  else if (id === 'artist') emit('artist')
  else if (id === 'release-edit') emit('releaseEdit')
  else if (id === 'release-visibility') emit('releaseVisibility')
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
  <UiModal v-if="fallback" :aria-label="t('artistSourceId.title')" @close="fallback = undefined">
    <div :class="$style.identity">
      <p>{{ t('artistSourceId.unavailable') }}</p>
      <label for="artist-source-copy-fallback">{{ t('artistSourceId.label', { provider: fallback.provider }) }}</label>
      <input id="artist-source-copy-fallback" :value="fallback.id" readonly @focus="($event.target as HTMLInputElement).select()">
      <UiButton type="button" variant="ghost" @click="fallback = undefined">
        {{ t('artistSourceId.close') }}
      </UiButton>
    </div>
  </UiModal>
</template>

<style module lang="scss">
.identity {
  display: grid;
  gap: var(--space-xs);

  p {
    margin: 0;
  }

  input {
    min-inline-size: 0;
    padding: var(--space-sm);
    color: var(--color-text-primary);
    background: var(--color-background);
    border: var(--border-width) solid var(--color-panel-border);
    border-radius: var(--radius-control);
  }
}
</style>
