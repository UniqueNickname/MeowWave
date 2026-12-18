<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { CatalogDestination, CatalogEntry, DiscoveryDestination } from '../../../shared/platform'
import { ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { CatalogMediaCard, useTrackMetadataStore } from '../../../entities/catalog-entry'
import { collectionReads, walkPages } from '../../../shared/collections'
import { readCatalogPage } from '../../../shared/platform'
import { UiMediaSlider } from '../../../shared/ui'

const props = defineProps<{ artist: DiscoveryDestination; revision: number }>()
const emit = defineEmits<{ open: [destination: CatalogDestination] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const profile = useTrackMetadataStore()
const releases = ref<Extract<CatalogEntry, { kind: 'release' }>[]>([])

watch([() => props.artist.id, () => props.revision, () => profile?.scope()], async ([artist], _, onCleanup) => {
  releases.value = []
  const control = new AbortController()
  onCleanup(() => control.abort())
  try {
    const matches = new Map<string, Extract<CatalogEntry, { kind: 'release' }>>()
    let pages = 0
    await walkPages<string | null>(null, async (cursor, signal) => {
      const page = await collectionReads.read(native => readCatalogPage({ kind: 'saved_albums' }, cursor, true, native), { signal })
      if (!page.cached) return null
      for (const item of page.items) {
        if (item.kind === 'release' && item.release.artists.some(credit => credit.discovery_id === artist)) {
          matches.set(item.release.id, item)
        }
      }
      return ++pages < 8 ? page.next_cursor : null
    }, { signal: control.signal })
    if (!control.signal.aborted) releases.value = [...matches.values()]
  } catch {
    // A missing profile cache cannot affect navigation in the independent snapshot.
  }
}, { immediate: true })
</script>

<template>
  <UiMediaSlider
    v-if="releases.length" :title="t('catalogLocalSavedReleases')"
    :previous-label="t('carouselPrevious')" :next-label="t('carouselNext')"
  >
    <CatalogMediaCard
      v-for="entry in releases" :key="entry.release.id" :entry="entry" discography local-artwork-only
      @open="emit('open', { kind: 'release', id: entry.release.id, title: entry.release.title, groupId: entry.release.group_id })"
    />
  </UiMediaSlider>
</template>
