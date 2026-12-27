<script setup lang="ts">
import type { components } from '@meowwave/api-client'
import type { AppLocale, Messages } from '../../../shared/i18n'
import { Ban, Copy, Disc3, ImagePlus, Music2, Pencil, Radio, ScanSearch, UserRoundPen } from '@lucide/vue'
import { computed, onScopeDispose, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { invoke, readImportMetadataConfig } from '../../../shared/platform'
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
  deduplicate?: boolean
}>()
const emit = defineEmits<{ radio: []; artwork: []; artist: []; album: []; recording: []; releaseEdit: []; deduplicated: [] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const state = ref<{ active: boolean; cached?: boolean }>()
const updating = ref(false)
const dedupBusy = ref(false)
let stopAnalysisNotice: (() => void) | undefined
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
onScopeDispose(() => { generation++; stopAnalysisNotice?.() })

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

async function deduplicate() {
  const artistId = props.artistId
  if (!artistId || !props.deduplicate || props.offline || dedupBusy.value) return
  const request = generation
  dedupBusy.value = true
  stopAnalysisNotice = notify.loading(t('artistDeduplicationRunning'))
  try {
    const config = await readImportMetadataConfig().catch(() => null)
    if (request !== generation) return
    if (config?.ai_enabled === false) notify.error(t('discographyAiDisabled'))
    const result = await invoke<components['schemas']['ArtistDeduplicationResult']>('catalog_artist_deduplicate', { artistId })
    if (request !== generation || artistId !== props.artistId) return
    if (!result || typeof result.partial !== 'boolean') throw new Error('INVALID_ANALYSIS_RESULT')
    if (result.partial) notify.error(t('artistDeduplicationPartial'))
    else notify.success(t('artistDeduplicationDone'))
    emit('deduplicated')
  } catch {
    if (request === generation) notify.error(t('artistDeduplicationFailed'))
  } finally {
    stopAnalysisNotice?.()
    stopAnalysisNotice = undefined
    dedupBusy.value = false
  }
}

const actions = computed(() => [
  ...(props.radio ? [{ id: 'radio', label: t('recommendationOpenRadio'), disabled: props.busy }] : []),
  ...(props.artistId ? [{
    id: 'recommendations', label: t(state.value?.active ? 'artistUndoDislike' : 'artistDislike'),
    disabled: !state.value || state.value.cached || props.offline || updating.value,
  }] : []),
  ...(sourceId.value ? [{ id: 'copy-source-id', label: t('artistSourceId.copy') }] : []),
  ...(props.editArtist ? [{ id: 'artist', divider: true, label: t('artistEditor.edit') }] : []),
  ...(props.editReleases ? [{ id: 'release-edit', label: t('releaseMergeEditMode') }] : []),
  ...(props.deduplicate ? [{ id: 'artist-deduplicate', label: t(dedupBusy.value ? 'artistDeduplicationRunning' : 'artistDeduplicationAction'), disabled: props.offline || dedupBusy.value }] : []),
  ...(props.createRecording ? [{ id: 'recording', label: t('recordingEditor.create') }] : []),
  ...(props.editAlbum ? [{ id: 'album', label: t('albumEditor.edit') }] : []),
  ...(props.artwork ? [{ id: 'artwork', label: t('catalogArtworkAdmin.edit') }] : []),
])
const icons = { 'artist-deduplicate': ScanSearch, 'release-edit': Pencil, 'copy-source-id': Copy, 'radio': Radio, recommendations: Ban, artwork: ImagePlus, artist: UserRoundPen, album: Disc3, recording: Music2 }

function select(id: string) {
  if (id === 'radio') emit('radio')
  else if (id === 'recommendations') void toggle()
  else if (id === 'copy-source-id') void copySourceId()
  else if (id === 'artwork') emit('artwork')
  else if (id === 'artist') emit('artist')
  else if (id === 'release-edit') emit('releaseEdit')
  else if (id === 'artist-deduplicate') void deduplicate()
  else if (id === 'album') emit('album')
  else if (id === 'recording') emit('recording')
}

watch(() => [props.artistId, props.discovery, props.offline], () => { void read() }, { immediate: true })
</script>

<template>
  <UiDropdownMenu
    v-if="actions.length" full-size align-start :label="t('trackActions', { title })"
    :actions="actions" :context="artistId ? { title, subtitle: t('catalogArtist'), circle: true, closeLabel: t('close') } : undefined" @select="select"
  >
    <template #action="{ action }">
      <component :is="icons[action.id as keyof typeof icons]" :size="20" aria-hidden="true" />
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
