<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { CatalogNavigationDestination, LocalCatalogDestination, LocalCatalogHit } from '../../../shared/platform'
import { onScopeDispose, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { localCatalogDestination } from '../../../shared/platform'
import { UiAlbumCard, UiButton, UiMediaSlider } from '../../../shared/ui'
import MetadataResults from './MetadataResults.vue'

const props = defineProps<{ view: LocalCatalogDestination; albums: LocalCatalogHit[]; cached: boolean; revision: number }>()
const emit = defineEmits<{ open: [destination: CatalogNavigationDestination] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const enrich = ref(false)
const online = ref(navigator.onLine)
function network() {
  online.value = navigator.onLine
  if (!online.value) enrich.value = false
}
window.addEventListener('online', network)
window.addEventListener('offline', network)
onScopeDispose(() => {
  window.removeEventListener('online', network)
  window.removeEventListener('offline', network)
})
watch([() => props.view.id, () => props.view.scope, () => props.revision], () => { enrich.value = false })
function related(kind: 'artist' | 'release', id: string, title: string) {
  emit('open', { kind: 'local_entity', scope: kind, id, title })
}
</script>

<template>
  <p role="status">
    {{ t(view.scope === 'artist' ? 'catalogLocalPrimaryOnly' : view.scope === 'release' ? 'catalogLocalUnknownOrder' : 'catalogLocalRecordingNote') }}
  </p>
  <div v-if="view.scope === 'recording' && view.display" :class="$style.related">
    <UiButton v-if="view.display.artist && view.display.artist_ref" variant="ghost" @click="related('artist', view.display.artist_ref, view.display.artist)">
      {{ view.display.artist }}
    </UiButton>
    <UiButton v-if="view.display.album && view.display.album_ref" variant="ghost" @click="related('release', view.display.album_ref, view.display.album)">
      {{ view.display.album }}
    </UiButton>
  </div>
  <UiMediaSlider v-if="albums.length" :title="t('catalogReleases')" :previous-label="t('carouselPrevious')" :next-label="t('carouselNext')">
    <UiAlbumCard v-for="album in albums" :key="album.external_id" :title="album.title" :subtitle="album.year?.toString()" @open="emit('open', localCatalogDestination(album))" />
  </UiMediaSlider>
  <UiButton v-if="view.scope !== 'artist' && view.display && online && !cached" variant="ghost" :aria-expanded="enrich" @click="enrich = !enrich">
    {{ t('catalogLocalCheckMetadata') }}
  </UiButton>
  <MetadataResults v-if="view.scope !== 'artist' && enrich && online && !cached" :query="view.title" :revision="revision" @open-catalog="emit('open', $event)" />
</template>

<style module lang="scss">
.related {
  display: flex;
  flex-wrap: wrap;
  gap: var(--space-xs);
}
</style>
