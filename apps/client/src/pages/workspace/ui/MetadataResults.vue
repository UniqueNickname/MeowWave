<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { CatalogDestination, CatalogFilter, MetadataCandidate } from '../../../shared/platform'
import { computed, onScopeDispose, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { importMetadataRelease, searchMetadata } from '../../../shared/platform'
import { UiAlbumCard, UiArtistCard, UiMediaSlider, UiTrackList, UiTrackRow } from '../../../shared/ui'

const props = defineProps<{ query: string; revision: number; filter?: CatalogFilter; audioSearch?: boolean }>()
const emit = defineEmits<{ openCatalog: [destination: CatalogDestination] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const items = ref<MetadataCandidate[]>([])
const busy = ref(false)
const failed = ref(false)
const stale = ref(false)
const importing = ref(false)
const importFailed = ref(false)
let generation = 0
onScopeDispose(() => { generation++ })

const artists = computed(() => [...new Map(items.value.flatMap(item => item['artist-credit']).filter(credit => credit.artist?.id).map(credit => [credit.artist!.id, credit.name])).entries()])
const releases = computed(() => [...new Map(items.value.flatMap(item => item.releases).map(release => [release.id, release])).values()])
async function search() {
  const request = ++generation
  items.value = []
  busy.value = true
  failed.value = false
  stale.value = false
  importFailed.value = false
  try {
    const result = await searchMetadata(props.query, props.filter)
    if (request !== generation) return
    items.value = [...new Map((result?.data?.recordings ?? []).map(item => [item.id, item])).values()]
    stale.value = result?.stale === true
  } catch {
    if (request === generation) failed.value = true
  } finally {
    if (request === generation) busy.value = false
  }
}

async function openRelease(id: string) {
  if (importing.value) return
  const request = generation
  importing.value = true
  importFailed.value = false
  try {
    const release = await importMetadataRelease(id)
    if (request !== generation) return
    emit('openCatalog', { kind: 'release', id: release.id, title: release.title, groupId: release.type === 'album' ? release.group_id : undefined })
  } catch {
    if (request === generation) importFailed.value = true
  } finally {
    importing.value = false
  }
}

function duration(ms: number) {
  const seconds = Math.floor(ms / 1000)
  return `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, '0')}`
}

watch([() => props.query, () => props.revision, () => props.filter], () => { void search() }, { immediate: true, flush: 'sync' })
</script>

<template>
  <section v-if="busy || failed || items.length" :aria-label="t('metadataCandidates')" :aria-busy="busy" :class="$style.metadata">
    <h2>{{ t('metadataCandidates') }}</h2>
    <p v-if="busy" role="status">
      {{ t('catalogLoading') }}
    </p>
    <p v-if="failed" role="status">
      {{ t('metadataUnavailable') }}
    </p>
    <p v-if="stale" role="status">
      {{ t('metadataStale') }}
    </p>
    <UiMediaSlider
      v-if="artists.length && (!filter || filter === 'artist')"
      :title="t('catalogArtists')" size="artist" :previous-label="t('carouselPrevious')" :next-label="t('carouselNext')"
    >
      <UiArtistCard v-for="[id, name] in artists" :key="id" :title="name" :interactive="false" />
    </UiMediaSlider>
    <UiMediaSlider
      v-if="releases.length"
      :title="t('catalogReleases')" :previous-label="t('carouselPrevious')" :next-label="t('carouselNext')"
    >
      <UiAlbumCard
        v-for="release in releases" :key="release.id" :title="release.title" :subtitle="t('catalogRelease')"
        :disabled="importing" @open="openRelease(release.id)"
      />
    </UiMediaSlider>
    <UiTrackList v-if="items.length && !audioSearch && (!filter || filter === 'recording')">
      <li v-for="(item, index) in items" :key="item.id">
        <UiTrackRow
          :title="item.title" :position="index + 1" :album="item.releases[0]?.title"
          :subtitle="[item['artist-credit'].map(credit => credit.name).join(', '), item.disambiguation].filter(Boolean).join(' · ')"
          :duration="item.length ? duration(item.length) : undefined"
        />
      </li>
    </UiTrackList>
    <p v-if="importFailed" role="alert">
      {{ t('musicPublishFailed') }}
    </p>
  </section>
</template>

<style module lang="scss">
.metadata {
  display: grid;
  gap: var(--space-sm);
  margin-block: var(--space-md);
}

</style>
