<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { CatalogTrack, LocalCatalogDestination, LocalCatalogHit } from '../../../shared/platform'
import { Download, Heart, ListPlus } from '@lucide/vue'
import { onScopeDispose, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { localCatalogDestination, resolveLocalRecording } from '../../../shared/platform'
import { notify, UiIconButton, UiTrackRow } from '../../../shared/ui'

const props = defineProps<{
  items: LocalCatalogHit[]
  start: number
  active: boolean
  canAdd: boolean
  revision: number
  unknownPosition?: boolean
  showDetails?: boolean
}>()
const emit = defineEmits<{ open: [destination: LocalCatalogDestination]; resolved: [externalId: string, recording: CatalogTrack]; play: [recording: CatalogTrack]; like: [recording: CatalogTrack]; download: [recording: CatalogTrack]; playlist: [recording: CatalogTrack] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const busy = ref<string>()
let generation = 0
watch(() => props.revision, () => { generation++; busy.value = undefined }, { flush: 'sync' })
onScopeDispose(() => { generation++ })

function duration(ms: number | null) {
  if (ms == null) return undefined
  const seconds = Math.floor(ms / 1000)
  return `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, '0')}`
}

async function act(entry: LocalCatalogHit, intent: 'history' | 'like' | 'download' | 'playlist') {
  if (!props.active || busy.value) return
  const epoch = ++generation
  busy.value = entry.external_id
  try {
    const recording = await resolveLocalRecording(entry.external_id, intent)
    if (epoch !== generation) return
    emit('resolved', entry.external_id, recording)
    if (intent === 'like') {
      if (!recording.like) throw new Error('Recording is not synchronized')
      if (!recording.like.active) emit('like', recording)
      return
    }
    if (intent === 'history') emit('play', recording)
    else if (intent === 'download') emit('download', recording)
    else emit('playlist', recording)
  } catch (error) {
    if (epoch === generation) notify.error(t((error instanceof Error ? error.message : error) === 'SYNC_CONFLICT' ? 'catalogIdentityAmbiguous' : 'catalogIdentityUnavailable'))
  } finally {
    if (epoch === generation) busy.value = undefined
  }
}
</script>

<template>
  <li v-for="(entry, index) in items" :key="entry.external_id">
    <UiTrackRow
      :data-catalog-seed-track="entry.external_id" :position="unknownPosition ? undefined : start + index + 1"
      :title="entry.title" :subtitle="entry.artist ?? undefined" :album="entry.album ?? undefined" :duration="duration(entry.duration_ms)"
      :disabled="!active || Boolean(busy)" :resolving="busy === entry.external_id"
      :play-label="active ? t('trackPlay', { title: entry.title }) : undefined"
      @play="act(entry, 'history')"
    >
      <template v-if="showDetails" #title>
        <button type="button" :class="$style.details" :aria-label="t('catalogLocalTrackDetails', { title: entry.title })" @click="$emit('open', localCatalogDestination(entry))">
          {{ entry.title }}
        </button>
      </template>
      <template v-if="active" #actions>
        <UiIconButton v-if="canAdd" compact :label="t('catalogSeedPlaylist', { title: entry.title })" :disabled="Boolean(busy)" @click="act(entry, 'playlist')">
          <ListPlus :size="18" aria-hidden="true" />
        </UiIconButton>
        <UiIconButton compact data-track-row-action="like" :label="t('trackLike', { title: entry.title })" :disabled="Boolean(busy)" @click="act(entry, 'like')">
          <Heart :size="18" aria-hidden="true" />
        </UiIconButton>
        <UiIconButton compact data-track-row-action="download" :label="t('catalogSeedDownload', { title: entry.title })" :disabled="Boolean(busy)" @click="act(entry, 'download')">
          <Download :size="18" aria-hidden="true" />
        </UiIconButton>
      </template>
    </UiTrackRow>
  </li>
</template>


<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.details {
  display: block;
  max-inline-size: 100%;
  padding: 0;
  overflow: hidden;
  border: 0;
  background: transparent;
  color: inherit;
  cursor: pointer;
  text-overflow: ellipsis;
  white-space: nowrap;

  @include type.text-inherit;
  @include type.text-underline;
}
</style>
