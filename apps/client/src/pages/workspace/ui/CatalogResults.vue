<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { CatalogDestination, CatalogEntry, CatalogFilter, CatalogTrack, CatalogView, ExternalTrack } from '../../../shared/platform'
import { FolderPlus, Headphones, Heart, ListPlus, Music2 } from '@lucide/vue'
import { computed, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { CatalogRow } from '../../../entities/catalog-entry'
import { ExternalSearchPanel } from '../../../features/discover-music'
import { readCatalogArtwork } from '../../../shared/platform/catalog'
import { UiButton } from '../../../shared/ui'
import MetadataResults from './MetadataResults.vue'
import SavedAlbumButton from './SavedAlbumButton.vue'

const props = defineProps<{
  view: CatalogView
  items: CatalogEntry[]
  cursor: string | null
  cached: boolean
  loading: boolean
  error?: keyof Messages
  likeSaving: boolean
  likesPending: boolean
  likeError?: keyof Messages
  canAddToPlaylist: boolean
  playlists?: { id: string; title: string }[]
  sourcePlayback: boolean
  audioBusy: boolean
  searchRevision: number
  libraryRevision?: number
}>()
defineEmits<{ filter: [value?: CatalogFilter]; more: []; enqueue: [recording: CatalogTrack]; addToPlaylist: [recording: CatalogTrack]; toggleLike: [recording: CatalogTrack]; sources: [recording: CatalogTrack]; playExternal: [track: ExternalTrack]; published: []; openCatalog: [destination: CatalogDestination]; albumChanged: [] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const matched = ref<CatalogTrack[]>([])
const releaseArtwork = ref<string | null>(null)
watch(() => props.view.kind === 'release' ? props.view.id : undefined, (id, _, onCleanup) => {
  releaseArtwork.value = null
  if (!id) return
  let active = true
  onCleanup(() => { active = false })
  void readCatalogArtwork('release', id, true).then((value) => {
    if (active) releaseArtwork.value = value
  }).catch(() => { /* optional artwork */ })
}, { immediate: true })
const externalQuery = computed(() => props.sourcePlayback && props.view.kind === 'search' ? props.view.query : undefined)
const showExternal = computed(() => Boolean(externalQuery.value && props.view.kind === 'search'
  && (!props.view.filter || props.view.filter === 'recording')))
watch([externalQuery, () => props.searchRevision], () => { matched.value = [] }, { flush: 'sync' })

const mergedItems = computed(() => {
  if (props.view.kind === 'release') return props.items
  const seen = new Set<string>()
  const entries: CatalogEntry[] = []
  for (const item of props.items) {
    const key = item.kind === 'recording' ? `track-${item.recording.id}` : item.kind === 'artist' ? `artist-${item.artist.id}` : `release-${item.release.id}`
    if (seen.has(key)) continue
    seen.add(key)
    entries.push(item)
  }
  if (showExternal.value) {
    for (const recording of matched.value) {
      const key = `track-${recording.id}`
      if (seen.has(key)) continue
      seen.add(key)
      entries.push({ kind: 'recording', recording })
    }
  }
  return entries
})
const matchedIds = computed(() => new Set(matched.value.map(track => track.id)))
const filters = [
  { value: undefined, label: 'catalogAll' },
  { value: 'recording', label: 'catalogRecordings' },
  { value: 'artist', label: 'catalogArtists' },
  { value: 'release', label: 'catalogReleases' },
] as const
</script>

<template>
  <section :class="$style.catalog" :aria-label="'title' in view ? view.title : t(view.kind === 'search' ? 'catalogResults' : view.kind === 'liked' ? 'libraryLikedTracks' : view.kind === 'saved_albums' ? 'libraryAlbums' : 'catalogRecent')" :aria-busy="loading">
    <div v-if="view.kind === 'search'" :class="$style.filters" role="group" :aria-label="t('catalogFilter')">
      <UiButton
        v-for="filter in filters"
        :key="filter.label"
        :class="$style.filter"
        variant="ghost"
        :aria-pressed="view.filter === filter.value"
        :data-catalog-filter="filter.value ?? 'all'"
        @click="$emit('filter', filter.value)"
      >
        {{ t(filter.label) }}
      </UiButton>
    </div>
    <h2 v-else-if="view.kind === 'recent'">
      {{ t('catalogRecent') }}
    </h2>
    <img v-if="view.kind === 'release' && releaseArtwork" :src="releaseArtwork" :alt="view.title" :class="$style['release-artwork']" @error="releaseArtwork = null">
    <SavedAlbumButton
      v-if="view.kind === 'release' && view.groupId"
      :key="view.groupId" :group-id="view.groupId" :library-revision="libraryRevision"
      @changed="$emit('albumChanged')"
    />
    <p v-if="cached" role="status" :class="$style.feedback">
      {{ t('catalogCached') }}
    </p>
    <p v-if="likesPending" role="status" :class="$style.feedback">
      {{ t('likesPending') }}
    </p>
    <ul v-if="mergedItems.length">
      <li v-for="(item, index) in mergedItems" :key="view.kind === 'release' ? index : item.kind === 'recording' ? `track-${item.recording.id}` : item.kind === 'artist' ? `artist-${item.artist.id}` : `release-${item.release.id}`">
        <CatalogRow :entry="item" navigable @open-artist="artist => $emit('openCatalog', { kind: 'artist', id: artist.id, title: artist.name })" />
        <UiButton
          v-if="item.kind === 'artist' || item.kind === 'release'" variant="ghost"
          @click="$emit('openCatalog', item.kind === 'artist' ? { kind: 'artist', id: item.artist.id, title: item.artist.name } : { kind: 'release', id: item.release.id, title: item.release.title, groupId: item.release.type === 'album' ? item.release.group_id : undefined })"
        >
          {{ t(item.kind === 'artist' ? 'catalogArtist' : 'catalogRelease') }}
        </UiButton>
        <small v-if="item.kind === 'recording' && matchedIds.has(item.recording.id)">{{ t('musicMatchedSource') }}</small>
        <UiButton
          v-if="sourcePlayback && item.kind === 'recording'" :class="$style.enqueue" variant="ghost"
          :aria-label="t('musicSourcesFor', { title: item.recording.title })" @click="$emit('sources', item.recording)"
        >
          <Headphones :size="19" aria-hidden="true" />
        </UiButton>
        <div v-if="item.kind === 'recording' && item.recording.like" :class="$style.like">
          <UiButton
            :class="$style.enqueue" variant="ghost" :disabled="likeSaving || item.recording.like.conflict"
            :aria-label="t('trackLike', { title: item.recording.title })" :aria-pressed="item.recording.like.active"
            @click="$emit('toggleLike', item.recording)"
          >
            <Heart :size="19" aria-hidden="true" />
          </UiButton>
          <small v-if="item.recording.like.conflict || (item.recording.like.pending && !likesPending)">
            {{ t(item.recording.like.conflict ? 'likeNeedsReview' : 'likePending') }}
          </small>
        </div>
        <UiButton
          v-if="canAddToPlaylist && item.kind === 'recording'" :class="$style.enqueue" variant="ghost"
          :aria-label="t('playlistAddTrack', { title: item.recording.title })" @click="$emit('addToPlaylist', item.recording)"
        >
          <FolderPlus :size="19" aria-hidden="true" />
        </UiButton>
        <UiButton
          v-if="item.kind === 'recording'"
          :class="$style.enqueue"
          variant="ghost"
          :aria-label="t('queueAddTrack', { title: item.recording.title })"
          :title="t('queueAddTrack', { title: item.recording.title })"
          @click="$emit('enqueue', item.recording)"
        >
          <ListPlus :size="19" aria-hidden="true" />
        </UiButton>
      </li>
    </ul>
    <p v-else-if="!showExternal && !loading && !error" :class="$style.empty" role="status">
      <Music2 :size="28" aria-hidden="true" />
      {{ t(view.kind === 'search' ? 'catalogNoMatches' : view.kind === 'liked' ? 'likedTracksEmpty' : view.kind === 'saved_albums' ? 'libraryNoAlbums' : 'catalogEmpty') }}
    </p>
    <p v-if="loading" role="status" :class="$style.feedback">
      {{ t('catalogLoading') }}
    </p>
    <p v-if="error" role="alert" :class="[$style.feedback, $style.error]">
      {{ t(error) }}
    </p>
    <p v-if="likeError" role="alert" :class="[$style.feedback, $style.error]">
      {{ t(likeError) }}
    </p>
    <UiButton
      v-if="cursor || (error && error !== 'catalogInvalidQuery')"
      id="catalog-more"
      variant="ghost"
      :disabled="loading"
      @click="$emit('more')"
    >
      {{ t(error ? 'authRetry' : 'catalogMore') }}
    </UiButton>
    <MetadataResults
      v-if="view.kind === 'search'"
      :query="view.query" :revision="searchRevision" :filter="view.filter" :audio-search="showExternal"
      @open-catalog="$emit('openCatalog', $event)"
    />
    <ExternalSearchPanel
      v-if="externalQuery"
      v-show="showExternal"
      :query="externalQuery" :revision="searchRevision" :audio-busy="audioBusy"
      :playlists="playlists"
      :catalog-empty="!mergedItems.length" :catalog-loading="loading" :catalog-failed="Boolean(error)"
      @matches="matched = $event"
      @play="track => $emit('playExternal', track)"
      @saved="$emit('published')"
    />
  </section>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.catalog {
  padding: clamp(1rem, 3vw, 2rem);
}

.release-artwork {
  display: block;
  inline-size: min(16rem, 100%);
  block-size: auto;
  margin-block-end: var(--space-md);
  border-radius: var(--radius-control);
}

.filters {
  display: flex;
  flex-wrap: wrap;
  gap: var(--space-xs);
  margin-block-end: var(--space-md);
}

.filter[aria-pressed='true'] {
  background: var(--color-selected);
}

:where(.catalog) h2 {
  @include type.text-style(section);

  margin-block: 0 var(--space-sm);
}

:where(.catalog) ul {
  margin: 0;
  padding: 0;
  list-style: none;
}

:where(.catalog) li {
  display: grid;
  grid-template-columns: minmax(0, 1fr) auto auto auto;
  align-items: center;
  gap: var(--space-xs);
}

:where(.catalog) li + li {
  border-block-start: 1px solid var(--color-panel-border);
}

.enqueue {
  padding-inline: var(--space-sm);
}

.like {
  display: grid;
  justify-items: center;
  color: var(--color-text-secondary);
}

.like [aria-pressed='true'] svg {
  fill: currentcolor;
}

.empty {
  display: grid;
  justify-items: center;
  gap: var(--space-sm);
  padding: var(--space-xl);
  text-align: center;
  color: var(--color-text-secondary);
}

.empty svg {
  color: var(--color-accent);
}

.feedback {
  margin: var(--space-sm);
  color: var(--color-text-secondary);
}

.error {
  color: var(--color-error);
}
</style>
