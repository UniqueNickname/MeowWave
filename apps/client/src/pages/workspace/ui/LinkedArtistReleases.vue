<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { CatalogDestination, CatalogEntry, DiscoveryDestination, DownloadItem } from '../../../shared/platform'
import { ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { CatalogMediaCard, useTrackMetadataStore } from '../../../entities/catalog-entry'
import { collectionReads, walkPages } from '../../../shared/collections'
import { readCatalogPage } from '../../../shared/platform'
import { UiMediaSlider, UiSkeleton } from '../../../shared/ui'

const props = defineProps<{ artist: DiscoveryDestination; revision: number; downloads?: DownloadItem[]; libraryRevision?: number }>()
const emit = defineEmits<{ open: [destination: CatalogDestination] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const profile = useTrackMetadataStore()
const loading = ref(true)
const releases = ref<Extract<CatalogEntry, { kind: 'release' }>[]>([])

watch([() => props.artist.id, () => props.revision, () => props.libraryRevision, () => props.downloads, () => profile?.scope()], async ([artist], _, onCleanup) => {
  loading.value = true
  releases.value = []
  const control = new AbortController()
  onCleanup(() => control.abort())
  try {
    const matches = new Map<string, Extract<CatalogEntry, { kind: 'release' }>>()
    await walkPages<string | null>(null, async (cursor, signal) => {
      const page = await collectionReads.read(native => readCatalogPage({ kind: 'offline_artist_albums', id: artist }, cursor, true, native), { signal })
      if (!page.cached) return null
      for (const item of page.items) {
        if (item.kind === 'release' && item.release.artists.some(credit => credit.discovery_id === artist)) {
          matches.set(item.release.id, item)
        }
      }
      return page.next_cursor
    }, { signal: control.signal })
    if (!control.signal.aborted) releases.value = [...matches.values()]
  } catch {
    // If the device has no readable library, do not substitute catalog-only albums.
  } finally {
    if (!control.signal.aborted) loading.value = false
  }
}, { immediate: true })
</script>

<template>
  <div v-if="loading" :class="$style.cards" role="status" :aria-label="t('loadingContent')">
    <UiSkeleton v-for="index in 4" :key="index" shape="square" />
  </div>
  <UiMediaSlider
    v-else-if="releases.length" :title="t('catalogDownloadedAlbums')"
    :previous-label="t('carouselPrevious')" :next-label="t('carouselNext')"
  >
    <CatalogMediaCard
      v-for="entry in releases" :key="entry.release.id" :entry="entry" discography local-artwork-only
      @open="emit('open', { kind: 'release', id: entry.release.id, title: entry.release.title, groupId: entry.release.group_id })"
    />
  </UiMediaSlider>
  <p v-else role="status" :class="$style.empty">
    {{ t('catalogNoDownloadedAlbums') }}
  </p>
</template>

<style module lang="scss">
.cards {
  display: flex;
  gap: var(--space-md);
  overflow: hidden;
  padding-block: var(--space-md);
}

.cards > * {
  flex: 0 0 min(10rem, 38%);
}

.empty {
  color: var(--color-text-muted);
}
</style>
