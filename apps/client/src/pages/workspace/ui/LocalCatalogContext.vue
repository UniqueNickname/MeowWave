<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { CatalogNavigationDestination, LocalCatalogDestination, LocalCatalogHit } from '../../../shared/platform'
import { Disc3 } from '@lucide/vue'
import { onScopeDispose, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { useTrackMetadataStore } from '../../../entities/catalog-entry'
import { localCatalogDestination } from '../../../shared/platform'
import { notify, UiButton } from '../../../shared/ui'
import { writeOfflineArtistLink } from '../model/offlineArtistLinks'
import LinkedArtistReleases from './LinkedArtistReleases.vue'
import MetadataResults from './MetadataResults.vue'

const props = defineProps<{ view: LocalCatalogDestination; albums: LocalCatalogHit[]; cached: boolean; revision: number; deviceSnapshot?: boolean; canEnableServerActions?: boolean }>()
const emit = defineEmits<{ open: [destination: CatalogNavigationDestination]; enableServerActions: [] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const profile = useTrackMetadataStore()
function unlinkArtist() {
  const artist = props.view.linkedArtist
  if (!artist) return
  if (!writeOfflineArtistLink(profile?.scope() ?? '', artist)) {
    notify.error(t('catalogArtistLinkFailed'))
    return
  }
  emit('open', artist)
}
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
  <div :class="$style.context">
    <p role="status" :class="$style.note">
      {{ t(view.scope === 'artist' ? 'catalogLocalPrimaryOnly' : view.scope === 'release' ? 'catalogLocalUnknownOrder' : 'catalogLocalRecordingNote') }} <template v-if="deviceSnapshot">
        {{ t('catalogLocalSavedAudio') }}
      </template>
    </p>
    <UiButton v-if="canEnableServerActions" variant="ghost" @click="emit('enableServerActions')">
      {{ t('deviceCatalogOnlineActions') }}
    </UiButton>
  </div>
  <div v-if="view.scope === 'recording' && view.display" :class="$style.related">
    <UiButton v-if="view.display.artist && view.display.artist_ref" variant="ghost" @click="related('artist', view.display.artist_ref, view.display.artist)">
      {{ view.display.artist }}
    </UiButton>
    <UiButton v-if="view.display.album && view.display.album_ref" variant="ghost" @click="related('release', view.display.album_ref, view.display.album)">
      {{ view.display.album }}
    </UiButton>
  </div>
  <LinkedArtistReleases v-if="view.linkedArtist" :artist="view.linkedArtist" :revision="revision" @open="emit('open', $event)" />
  <section v-if="albums.length" aria-labelledby="local-release-heading">
    <h2 id="local-release-heading">
      {{ t('catalogReleases') }}
    </h2>
    <ul :class="$style.releases">
      <li v-for="album in albums" :key="album.external_id">
        <UiButton :class="$style.release" variant="ghost" @click="emit('open', localCatalogDestination(album))">
          <Disc3 :size="16" aria-hidden="true" />
          <span :class="$style['release-title']">{{ album.title }}</span>
          <span v-if="album.year" :class="$style.year">{{ album.year }}</span>
        </UiButton>
      </li>
    </ul>
  </section>
  <UiButton v-if="view.scope !== 'artist' && view.display && online && !cached" variant="ghost" :aria-expanded="enrich" @click="enrich = !enrich">
    {{ t('catalogLocalCheckMetadata') }}
  </UiButton>
  <MetadataResults v-if="view.scope !== 'artist' && enrich && online && !cached" :query="view.title" :revision="revision" @open-catalog="emit('open', $event)" />
  <UiButton v-if="view.linkedArtist" variant="ghost" @click="unlinkArtist">
    {{ t('catalogUnlinkOfflineArtist') }}
  </UiButton>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.context {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: var(--space-xs) var(--space-md);
}

.note {
  margin: 0;
  color: var(--color-text-muted);

  @include type.text-style(secondary);
}

.releases {
  display: grid;
  grid-template-columns: repeat(auto-fit, minmax(min(100%, 18rem), 1fr));
  gap: var(--space-xs) var(--space-md);
  margin: 0;
  padding: 0;
  list-style: none;
}

.release {
  inline-size: 100%;

  @include type.text-align-start;
}

.release-title {
  flex: 1;
  min-inline-size: 0;
  overflow-wrap: anywhere;
}

.year {
  color: var(--color-text-muted);

  @include type.text-style(secondary);
}


.related {
  display: flex;
  flex-wrap: wrap;
  gap: var(--space-xs);
}
</style>
