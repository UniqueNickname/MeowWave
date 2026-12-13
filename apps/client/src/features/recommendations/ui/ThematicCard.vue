<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { ThematicCollection } from '../model/thematicCollections'
import { Music2 } from '@lucide/vue'
import { computed, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { readCatalogArtwork } from '../../../shared/platform/catalog'
import { readDiscoveryArtwork } from '../../../shared/platform/discovery'
import { UiAlbumCard } from '../../../shared/ui'
import { mixArtworkTracks } from '../model/dailyMixSummary'
import { thematicTitleKey } from '../model/thematicCollections'
import { recommendationTracks } from '../model/tracks'

const props = defineProps<{ theme: ThematicCollection }>()
defineEmits<{ open: [] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const tracks = computed(() => recommendationTracks(props.theme.items).flatMap(track => track.kind === 'catalog' ? [track.recording] : []))
const tiles = computed(() => mixArtworkTracks(tracks.value))
const artwork = ref<(string | null)[]>([])
watch(() => JSON.stringify(tiles.value.map(track => [track.id, track.metadata?.artwork_url])), (_, __, onCleanup) => {
  let active = true
  onCleanup(() => { active = false })
  artwork.value = []
  void Promise.all(tiles.value.map(async (track) => {
    const local = await readCatalogArtwork('recording', track.id).catch(() => null)
    const url = track.metadata?.artwork_url
    return local ?? (url ? await readDiscoveryArtwork(url).catch(() => null) : null)
  })).then((images) => {
    if (active) artwork.value = images
  })
}, { immediate: true })
</script>

<template>
  <UiAlbumCard :title="t(thematicTitleKey(theme.collection))" :subtitle="t('recommendationTrackCount', { count: tracks.length })" @open="$emit('open')">
    <template #fallback>
      <span :class="$style.collage">
        <span v-for="index in 4" :key="index" :class="$style.tile">
          <img v-if="artwork[index - 1]" :src="artwork[index - 1] ?? undefined" alt="">
          <Music2 v-else :size="24" aria-hidden="true" />
        </span>
      </span>
    </template>
  </UiAlbumCard>
</template>

<style module lang="scss">
.collage {
  display: grid;
  grid-template-columns: repeat(2, minmax(0, 1fr));
  grid-template-rows: repeat(2, minmax(0, 1fr));
  inline-size: 100%;
  block-size: 100%;
  aspect-ratio: 1;
}

.tile {
  display: grid;
  place-items: center;
  overflow: hidden;
  background: var(--color-field);
}

.tile img {
  inline-size: 100%;
  block-size: 100%;
  object-fit: cover;
}
</style>
