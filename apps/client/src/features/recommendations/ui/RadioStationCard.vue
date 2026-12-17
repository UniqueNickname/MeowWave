<script setup lang="ts">
import type { RecommendationStation } from '../../../shared/platform/recommendations'
import { Radio } from '@lucide/vue'
import { ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { readCatalogArtwork } from '../../../shared/platform/catalog'
import { readDiscoveryArtwork } from '../../../shared/platform/discovery'
import { retryOptionalArtwork } from '../../../shared/platform/optionalArtwork'
import { UiAlbumCard, UiArtistCard } from '../../../shared/ui'

const props = defineProps<{ station: RecommendationStation; enabled: boolean; separateOpen?: boolean }>()
defineEmits<{ play: []; open: [] }>()
const { t } = useI18n({ useScope: 'global' })
const artwork = ref<string | null>(null)
watch([() => props.station.seed_id, () => props.station.seed_kind, () => props.station.artwork_url], ([id, kind, url], _, onCleanup) => {
  artwork.value = null
  if (kind !== 'recording' && !url) return
  onCleanup(retryOptionalArtwork(async () => {
    const local = kind === 'recording' ? await readCatalogArtwork('recording', id).catch(() => null) : null
    return local ?? (url ? await readDiscoveryArtwork(url).catch(() => null) : null)
  }, (value) => { artwork.value = value }))
}, { immediate: true })
</script>

<template>
  <component
    :is="station.seed_kind === 'artist' ? UiArtistCard : UiAlbumCard"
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
