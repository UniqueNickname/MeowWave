<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { DiscoveryDestination, LocalCatalogDestination, LocalCatalogHit } from '../../../shared/platform'
import { ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { useTrackMetadataStore } from '../../../entities/catalog-entry'
import { collectionReads } from '../../../shared/collections'
import { localCatalogDestination, readCatalogSearchPage, readLocalCatalogEntity } from '../../../shared/platform'
import { notify, UiArtistCard, UiButton } from '../../../shared/ui'
import { readOfflineArtistLink, writeOfflineArtistLink } from '../model/offlineArtistLinks'

const props = defineProps<{ artist?: DiscoveryDestination }>()
const emit = defineEmits<{ retry: []; open: [destination: LocalCatalogDestination] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const profile = useTrackMetadataStore()
const matches = ref<LocalCatalogHit[]>([])
const normalizeName = (name: string) => name.normalize('NFKC').trim().toLowerCase()

function attach(entry: LocalCatalogHit) {
  const artist = props.artist
  if (!artist || !writeOfflineArtistLink(profile?.scope() ?? '', artist, entry.external_id)) {
    notify.error(t('catalogArtistLinkFailed'))
    return
  }
  emit('open', { ...localCatalogDestination(entry), linkedArtist: artist })
}

// Only a choice confirmed in this profile can initiate an automatic redirect.
watch([() => props.artist?.id, () => props.artist?.title, () => profile?.scope()], async (_, __, onCleanup) => {
  matches.value = []
  const artist = props.artist
  if (!artist?.title) return
  const control = new AbortController()
  onCleanup(() => control.abort())
  const linked = readOfflineArtistLink(profile?.scope() ?? '', artist)
  if (linked) {
    try {
      const page = await collectionReads.read(signal => readLocalCatalogEntity({ kind: 'local_entity', scope: 'artist', id: linked, title: artist.title }, null, true, signal), { signal: control.signal })
      if (control.signal.aborted) return
      const entry = page.catalog_entity
      if (page.device_snapshot && entry?.entity === 'artist' && entry.external_id === linked) {
        emit('open', { ...localCatalogDestination(entry), linkedArtist: artist })
        return
      }
    } catch {
      if (control.signal.aborted) return
      // The chosen artist can be absent from a replacement snapshot.
    }
  }
  try {
    const page = await collectionReads.read(signal => readCatalogSearchPage({ kind: 'search', query: artist.title, filter: 'artist' }, null, true, signal), { signal: control.signal })
    if (!control.signal.aborted && page.device_snapshot) {
      const name = normalizeName(artist.title)
      matches.value = page.items.flatMap(item => item.kind === 'catalog_only' && item.entry.entity === 'artist' && normalizeName(item.entry.title) === name ? [item.entry] : [])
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
  <section v-if="matches.length" aria-labelledby="offline-artist-choices">
    <h2 id="offline-artist-choices">
      {{ t('catalogLocalArtistAlternatives') }}
    </h2>
    <ul :class="$style.choices">
      <li v-for="entry in matches" :key="entry.external_id">
        <UiArtistCard
          :title="entry.title" :subtitle="t('catalogSnapshotArtistRef', { id: entry.external_id.slice(-8) })"
          @open="emit('open', localCatalogDestination(entry))"
        />
        <UiButton variant="ghost" :aria-label="t('catalogLinkOfflineArtistDetail', { title: entry.title, id: entry.external_id.slice(-8) })" @click="attach(entry)">
          {{ t('catalogLinkOfflineArtist') }}
        </UiButton>
      </li>
    </ul>
  </section>
</template>

<style module lang="scss">
.error {
  color: var(--color-error);
}

.choices {
  display: flex;
  flex-wrap: wrap;
  gap: var(--space-md);
  margin: 0;
  padding: 0;
  list-style: none;
}
</style>
