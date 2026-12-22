<script setup lang="ts">
import type { ContextItem } from '../../../entities/playback-queue'
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { DownloadItem } from '../../../shared/platform'
import { computed } from 'vue'
import { useI18n } from 'vue-i18n'
import { CatalogRow } from '../../../entities/catalog-entry'
import { PlaybackLikeButton, TrackMenuButton, trackMenuTarget } from '../../../entities/playback-queue'
import { UiTrackRow } from '../../../shared/ui'

const props = defineProps<{ item: ContextItem; download?: DownloadItem; active?: boolean; playing?: boolean; disabled?: boolean; position?: number; localArtworkOnly?: boolean; artistColumn?: boolean }>()
defineEmits<{ play: [item: ContextItem] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const track = computed(() => props.item.track)
const title = computed(() => track.value.kind === 'catalog' ? track.value.recording.title : track.value.track.title)
const artist = computed(() => {
  const value = track.value
  if (value.kind === 'discovery') return value.track.contributors?.map(artist => artist.name).join(', ') || value.track.artist.name
  if (value.kind === 'external') return value.track.artists?.join(', ') || value.track.channel || undefined
  return undefined
})
const duration = computed(() => {
  const value = track.value
  if (value.kind === 'catalog' || !value.track.duration_ms) return undefined
  const seconds = Math.floor(value.track.duration_ms / 1000)
  return `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, '0')}`
})
</script>

<template>
  <CatalogRow
    v-if="track.kind === 'catalog'" :entry="{ kind: 'recording', recording: track.recording }"
    :album="track.album" :artist-column="artistColumn" :discovery-artwork="track.discoveryArtwork" prefer-known-artwork :download="download"
    :active="active" :playing="playing" :disabled="disabled" :position="position" :local-artwork-only="localArtworkOnly"
    :play-label="t('trackPlay', { title })" @play="$emit('play', item)"
  >
    <template #actions>
      <slot name="track-download" :track="track" />
      <PlaybackLikeButton :track="track" show-unavailable />
    </template>
    <template #menu>
      <TrackMenuButton :target="trackMenuTarget(track)" />
    </template>
  </CatalogRow>
  <UiTrackRow
    v-else :title="title" :subtitle="artist" :duration="duration"
    :artist-column="artistColumn" :album="artistColumn ? artist : track.kind === 'discovery' ? track.track.album?.title : undefined"
    :artwork="track.kind === 'discovery' ? track.artwork : undefined"
    :active="active" :playing="playing" :disabled="disabled" :position="position"
    :play-label="t('trackPlay', { title })" @play="$emit('play', item)"
  >
    <template #actions>
      <PlaybackLikeButton :track="track" />
    </template>
    <template #menu>
      <TrackMenuButton :target="trackMenuTarget(track)" />
    </template>
  </UiTrackRow>
</template>
