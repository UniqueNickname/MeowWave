<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { LocalCatalogDestination, LocalCatalogHit } from '../../../shared/platform'
import { ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { collectionReads } from '../../../shared/collections'
import { localCatalogDestination, readCatalogSearchPage } from '../../../shared/platform'
import { UiArtistCard, UiButton, UiMediaSlider } from '../../../shared/ui'

const props = defineProps<{ artistTitle?: string }>()
const emit = defineEmits<{ retry: []; open: [destination: LocalCatalogDestination] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const matches = ref<LocalCatalogHit[]>([])

// Discovery and snapshot artist identities belong to different namespaces.
// A same-name hit is a choice, never evidence to redirect or attach releases.
watch(() => props.artistTitle, async (query, _, onCleanup) => {
  matches.value = []
  if (!query) return
  const control = new AbortController()
  onCleanup(() => control.abort())
  try {
    const page = await collectionReads.read(signal => readCatalogSearchPage({ kind: 'search', query, filter: 'artist' }, null, true, signal), { signal: control.signal })
    if (!control.signal.aborted && page.device_snapshot) {
      matches.value = page.items.flatMap(item => item.kind === 'catalog_only' && item.entry.entity === 'artist' ? [item.entry] : [])
    }
  } catch {
    // The online failure remains visible when no device snapshot can be read.
  }
}, { immediate: true })
</script>

<template>
  <p role="alert" :class="$style.error">
    {{ t('metadataUnavailable') }}
  </p>
  <UiButton variant="ghost" @click="emit('retry')">
    {{ t('authRetry') }}
  </UiButton>
  <UiMediaSlider
    v-if="matches.length" :title="t('catalogLocalArtistAlternatives')" size="artist"
    :previous-label="t('carouselPrevious')" :next-label="t('carouselNext')"
  >
    <UiArtistCard
      v-for="entry in matches" :key="entry.external_id" :title="entry.title"
      :subtitle="t('catalogSnapshotArtistRef', { id: entry.external_id.slice(-8) })"
      @open="emit('open', localCatalogDestination(entry))"
    />
  </UiMediaSlider>
</template>

<style module lang="scss">
.error {
  color: var(--color-error);
}
</style>
