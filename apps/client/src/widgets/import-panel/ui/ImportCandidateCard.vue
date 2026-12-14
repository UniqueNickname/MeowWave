<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { CatalogTrack } from '../../../shared/platform'
import { CheckCircle, Circle, Download, Music2 } from '@lucide/vue'
import { computed, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { useTrackMetadata } from '../../../entities/catalog-entry'
import { readCatalogArtwork } from '../../../shared/platform/catalog'

const props = defineProps<{
  candidate: CatalogTrack
  selected: boolean
  disabled: boolean
  downloaded?: boolean
  distinguishId?: boolean
}>()
defineEmits<{ choose: [] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const track = useTrackMetadata(() => props.candidate)
const artwork = ref<string | null>(null)
let artworkRevision = 0
watch(() => props.candidate.id, async (id) => {
  const revision = ++artworkRevision
  artwork.value = null
  const image = await readCatalogArtwork('recording', id).catch(() => null)
  if (revision === artworkRevision)
    artwork.value = image
}, { immediate: true })
const versionKeys: Record<string, keyof Messages> = {
  original: 'musicVersionOriginal',
  live: 'catalogVersionLive',
  remix: 'catalogVersionRemix',
  acoustic: 'catalogVersionAcoustic',
  unknown: 'musicVersionUnknown',
}
const version = computed(() => versionKeys[track.value?.version_kind ?? 'unknown'])
const duration = computed(() => {
  const ms = track.value?.duration_ms
  if (ms === undefined || ms === null)
    return '—'
  const seconds = Math.floor(ms / 1000)
  return `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, '0')}`
})
</script>

<template>
  <button
    type="button" :class="[$style.card, { [$style.selected]: selected }]"
    :aria-pressed="selected" :disabled="disabled" @click="$emit('choose')"
  >
    <span :class="$style.artwork">
      <img v-if="artwork" :src="artwork" alt="" loading="lazy" @error="artwork = null">
      <Music2 v-else :size="24" aria-hidden="true" />
    </span>
    <span :class="$style.copy">
      <strong>{{ track?.title || candidate.title }}</strong>
      <span>{{ (track?.artists ?? candidate.artists).map(artist => artist.name).join(', ') || '—' }}</span>
      <span>{{ t('importColumnAlbum') }}: {{ track?.metadata?.album_title || t('importUnknownAlbum') }}</span>
      <span>{{ duration }} · {{ version ? t(version) : track?.version_kind }}</span>
      <span v-if="downloaded" :class="$style.downloaded"><Download :size="14" aria-hidden="true" /> {{ t('importLocalDownload') }}</span>
      <span v-if="distinguishId" :class="$style.identity">{{ t('importCatalogId') }}: {{ candidate.id }}</span>
    </span>
    <CheckCircle v-if="selected" :size="22" aria-hidden="true" />
    <Circle v-else :size="22" aria-hidden="true" />
  </button>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.card {
  display: grid;
  grid-template-columns: auto minmax(0, 1fr) auto;
  align-items: center;
  gap: var(--space-sm);
  inline-size: 100%;
  padding: var(--space-sm);
  border: var(--border-width) solid var(--color-panel-border);
  border-radius: var(--radius-control);
  background: var(--color-surface);
  color: var(--color-text-primary);
  cursor: pointer;

  @include type.text-align-start;
}

.card:disabled {
  cursor: default;
}

.card:hover:enabled, .card.selected {
  border-color: var(--color-accent);
  background: var(--color-selected);
}

.artwork {
  display: grid;
  place-items: center;
  inline-size: 3.5rem;
  aspect-ratio: 1;
  overflow: hidden;
  border-radius: var(--radius-control);
  background: var(--color-field);
  color: var(--color-accent);
}

.artwork img {
  inline-size: 100%;
  block-size: 100%;
  object-fit: cover;
}

.copy {
  display: grid;
  min-inline-size: 0;
  gap: var(--space-xs);
  overflow-wrap: anywhere;
}

.copy > span {
  color: var(--color-text-secondary);

  @include type.text-style(secondary);
}

.copy .downloaded {
  display: flex;
  align-items: center;
  gap: var(--space-xs);
  color: var(--color-accent);
}

.copy .identity {
  @include type.text-style(compact);
}
</style>
