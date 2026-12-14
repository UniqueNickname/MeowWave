<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { ReviewCandidate } from '../model/importReview'
import { CheckCircle, Circle, Download, Music2 } from '@lucide/vue'
import { computed, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { readCatalogArtwork } from '../../../shared/platform/catalog'
import { readDiscoveryArtwork } from '../../../shared/platform/discovery'

const props = defineProps<{ candidate: ReviewCandidate; disabled: boolean; recommended?: boolean }>()
defineEmits<{ choose: [] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const artwork = ref<string | null>(null)
let artworkRevision = 0
watch(() => props.candidate.key, async () => {
  const revision = ++artworkRevision
  artwork.value = null
  const candidate = props.candidate
  const image = await (candidate.target.kind === 'local'
    ? readCatalogArtwork('recording', candidate.target.id)
    : candidate.artwork ? readDiscoveryArtwork(candidate.artwork) : Promise.resolve(null)).catch(() => null)
  if (revision === artworkRevision) artwork.value = image
}, { immediate: true })
const versionKeys: Record<string, keyof Messages> = {
  original: 'musicVersionOriginal', live: 'catalogVersionLive', remix: 'catalogVersionRemix',
  acoustic: 'catalogVersionAcoustic',
}
const version = computed(() => props.candidate.version ? versionKeys[props.candidate.version] : undefined)
const duration = computed(() => {
  if (!props.candidate.length) return '—'
  const seconds = Math.floor(props.candidate.length / 1000)
  return `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, '0')}`
})
</script>

<template>
  <button
    type="button" data-import-match :class="[$style.card, { [$style.selected]: candidate.selected }]"
    :aria-pressed="candidate.selected" :disabled="disabled" @click="$emit('choose')"
  >
    <span :class="$style.artwork">
      <img v-if="artwork" :src="artwork" alt="" loading="lazy" @error="artwork = null">
      <Music2 v-else :size="24" aria-hidden="true" />
    </span>
    <span :class="$style.copy">
      <strong>{{ candidate.title }}</strong>
      <span>{{ candidate.artists.join(', ') || '—' }}</span>
      <span>{{ t('importColumnAlbum') }}: {{ candidate.album || t('importUnknownAlbum') }}</span>
      <span>{{ duration }}<template v-if="candidate.versionHint || version"> · {{ candidate.versionHint || (version && t(version)) }}</template></span>
      <span v-if="candidate.matchesAlbum" :class="$style.downloaded">{{ t(recommended ? 'importJobRecommendedAlbum' : 'importJobSameAlbum') }}</span>
      <span v-if="candidate.downloaded" :class="$style.downloaded"><Download :size="14" aria-hidden="true" /> {{ t('importLocalDownload') }}</span>
      <span v-if="candidate.count > 1">{{ t('importJobGroupedChoices', { count: candidate.count }) }}</span>
    </span>
    <CheckCircle v-if="candidate.selected" :size="22" aria-hidden="true" />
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

</style>
