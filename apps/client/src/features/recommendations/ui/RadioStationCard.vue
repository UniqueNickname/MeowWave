<script setup lang="ts">
import type { RecommendationStation } from '../../../shared/platform/recommendations'
import { Radio } from '@lucide/vue'
import { ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { readCatalogArtwork } from '../../../shared/platform/catalog'
import { readDiscoveryArtwork } from '../../../shared/platform/discovery'
import { retryOptionalArtwork } from '../../../shared/platform/optionalArtwork'
import { UiAlbumCard, UiArtistCard, UiButton, UiMediaListItem } from '../../../shared/ui'

const props = defineProps<{ station: RecommendationStation; enabled: boolean; separateOpen?: boolean; summary?: boolean; offline?: boolean }>()
defineEmits<{ play: []; open: [] }>()
const { t } = useI18n({ useScope: 'global' })
const artwork = ref<string | null>(null)
watch([() => props.station.seed_id, () => props.station.seed_kind, () => props.station.artwork_url, () => props.offline], ([id, kind, url, offline], _, onCleanup) => {
  artwork.value = null
  const desktop = document.documentElement.hasAttribute('data-ambient-desktop')
  if (!desktop && kind !== 'recording' && !url) return
  onCleanup(retryOptionalArtwork(async () => {
    const local = desktop || kind === 'recording' ? await readCatalogArtwork(kind, id, false, Boolean(offline)).catch(() => null) : null
    return local ?? (url ? await readDiscoveryArtwork(url, Boolean(offline)).catch(() => null) : null)
  }, (value) => { artwork.value = value }))
}, { immediate: true })
</script>

<template>
  <div v-if="summary" data-radio-last-station :class="$style.summary">
    <UiMediaListItem :title="station.title ?? ''" :artwork="artwork" :circle="station.seed_kind === 'artist'" :subtitle="t(station.seed_kind === 'artist' ? 'recommendationArtistStation' : 'recommendationTrackStation')" @open="$emit('open')" />
    <UiButton :disabled="!enabled" variant="soft" @click="$emit('open')">
      <Radio :size="20" aria-hidden="true" /> {{ t('recommendationOpenRadio') }}
    </UiButton>
  </div>
  <component
    :is="station.seed_kind === 'artist' ? UiArtistCard : UiAlbumCard" v-else data-radio-station-card
    :title="station.title ?? ''" :artwork="artwork" :interactive="enabled"
    :subtitle="t(station.seed_kind === 'artist' ? 'recommendationArtistStation' : 'recommendationTrackStation')"
    :play-label="enabled ? t('recommendationStartRadio') : undefined"
    @open="separateOpen ? $emit('open') : $emit('play')" @play="$emit('play')"
  >
    <template #fallback>
      <Radio :size="30" aria-hidden="true" />
    </template>
  </component>
</template>

<style module lang="scss">
.summary {
  display: flex;
  align-items: center;
  gap: 16px;
  padding-block-start: 20px;
  border-block-start: 1px solid var(--glass-border);

  --ag-library-artwork: 78px;
  --ag-library-inline-padding: 0;
  --ag-library-row-padding: 0;
  --ag-library-gap: 24px;
}

.summary > :first-child {
  flex: 1;
}

.summary > :last-child {
  flex: none;
  min-inline-size: 194px;
}
</style>
