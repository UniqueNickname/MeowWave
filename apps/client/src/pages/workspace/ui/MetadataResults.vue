<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { CatalogDestination, CatalogFilter, MetadataCandidate } from '../../../shared/platform'
import { computed, onScopeDispose, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { importMetadataRelease, searchMetadata } from '../../../shared/platform'
import { UiAlbumCard, UiArtistCard, UiButton, UiField, UiMediaSlider, UiTrackList, UiTrackRow } from '../../../shared/ui'

const props = defineProps<{ query: string; revision: number; filter?: CatalogFilter; audioSearch?: boolean; artistReleases?: boolean }>()
const emit = defineEmits<{ openCatalog: [destination: CatalogDestination] }>()
const RELEASE_PATH = /^\/release\/([0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12})\/?$/i
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const items = ref<MetadataCandidate[]>([])
const busy = ref(false)
const failed = ref(false)
const stale = ref(false)
const importing = ref(false)
const importFailed = ref(false)
const offset = ref(0)
const more = ref(false)
const directLink = ref('')
const invalidLink = ref(false)
let generation = 0
onScopeDispose(() => { generation++ })

const artists = computed(() => [...new Map(items.value.flatMap(item => item['artist-credit']).filter(credit => credit.artist?.id).map(credit => [credit.artist!.id, credit.name])).entries()])
const releases = computed(() => [...new Map(items.value.flatMap(item => item.releases).map(release => [release.id, release])).values()])
async function search(append = false) {
  const request = ++generation
  if (!append) {
    items.value = []
    offset.value = 0
    more.value = false
  }
  busy.value = true
  failed.value = false
  stale.value = false
  importFailed.value = false
  try {
    const result = await searchMetadata(props.query, props.artistReleases ? 'artist' : undefined, undefined, offset.value)
    if (request !== generation) return
    const rows = result?.data?.recordings ?? []
    const normalized = props.query.normalize('NFKC').trim().toLowerCase()
    const filtered = props.artistReleases ? rows.filter(item => item['artist-credit'].some(credit => [credit.name, credit.artist?.name].some(name => name?.normalize('NFKC').trim().toLowerCase() === normalized))) : rows
    items.value = [...new Map([...(append ? items.value : []), ...filtered].map(item => [item.id, item])).values()]
    more.value = offset.value < 500 && rows.length === 25 && (result?.data?.count ?? 0) > offset.value + 25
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

function loadMore() {
  if (busy.value || !more.value)
    return
  offset.value += 25
  void search(true)
}

function openLink() {
  invalidLink.value = false
  try {
    const url = new URL(directLink.value.trim())
    const match = RELEASE_PATH.exec(url.pathname)
    if (url.protocol !== 'https:' || url.hostname !== 'musicbrainz.org' || url.username || url.password || url.port || !match?.[1])
      throw new Error('Invalid release URL')
    void openRelease(match[1])
  }
  catch {
    invalidLink.value = true
  }
}

function duration(ms: number) {
  const seconds = Math.floor(ms / 1000)
  return `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, '0')}`
}

watch([() => props.query, () => props.revision, () => props.filter], () => { void search() }, { immediate: true, flush: 'sync' })
</script>

<template>
  <section :aria-label="t('metadataCandidates')" :aria-busy="busy" :class="$style.metadata">
    <h2>{{ t('metadataMusicBrainzResults') }}</h2>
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
      v-if="!artistReleases && artists.length && (!filter || filter === 'artist')"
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
    <UiTrackList v-if="items.length && !artistReleases && (!filter || filter === 'recording')">
      <li v-for="(item, index) in items" :key="item.id">
        <UiTrackRow
          :title="item.title" :position="index + 1" :album="item.releases[0]?.title"
          :subtitle="[item['artist-credit'].map(credit => credit.name).join(', '), item.disambiguation].filter(Boolean).join(' · ')"
          :duration="item.length ? duration(item.length) : undefined"
        />
      </li>
    </UiTrackList>
    <UiButton v-if="more" variant="ghost" :disabled="busy" @click="loadMore">
      {{ t('catalogMore') }}
    </UiButton>
    <p v-if="artistReleases && !busy && !failed && !releases.length">
      {{ t('catalogNoMatches') }}
    </p>
    <form :class="$style.direct" @submit.prevent="openLink">
      <UiField id="metadata-release-link" v-model="directLink" :label="t('metadataReleaseLink')" :disabled="importing" placeholder="https://musicbrainz.org/release/…" />
      <UiButton type="submit" :disabled="importing || !directLink.trim()">
        {{ t('metadataOpenOfficialRelease') }}
      </UiButton>
    </form>
    <p v-if="invalidLink" role="alert">
      {{ t('metadataInvalidReleaseLink') }}
    </p>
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

.direct {
  display: grid;
  gap: var(--space-xs);
}
</style>
