<script setup lang="ts">
import type { PlaybackTrack } from '../../../entities/playback-queue'
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { CatalogNavigationDestination, DownloadItem } from '../../../shared/platform'
import type { DownloadedCollectionRow } from '../model/downloadedCollection'
import { computed, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { CatalogRow } from '../../../entities/catalog-entry'
import { catalogPlaybackTracks, PlaybackLikeButton, TrackMenuButton, trackMenuTarget } from '../../../entities/playback-queue'
import { TrackDownloadButton, usePriorityDownloadRows, useProvidedDownloadInventory } from '../../../features/manage-downloads'
import { UiButton, UiCollectionActions, UiTrackList, UiTrackListSkeleton } from '../../../shared/ui'
import { downloadedCollectionRows } from '../model/downloadedCollection'

const props = defineProps<{
  rows: DownloadedCollectionRow[]
  library?: boolean
  playing?: boolean
  activeRecordingId?: string
  sourcePlayback: boolean
  audioBusy: boolean
  downloadBusy?: boolean
  offline: boolean
}>()
const emit = defineEmits<{ open: [destination: CatalogNavigationDestination]; play: [tracks: PlaybackTrack[], index: number, shuffled?: boolean]; removeDownload: [item: DownloadItem] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const inventory = useProvidedDownloadInventory()
const rows = computed(() => props.library ? downloadedCollectionRows(inventory.downloadItems.value) : props.rows)
const pageSize = 20
const visibleCount = ref(pageSize)
usePriorityDownloadRows(registry => props.library ? registry.slice(0, visibleCount.value + pageSize).map(item => item.recording_id) : [])
const visibleRows = computed(() => props.library ? rows.value.slice(0, visibleCount.value) : rows.value)
watch(() => props.library, () => { visibleCount.value = pageSize })
const sentinel = ref<HTMLElement>()
const hasMore = computed(() => props.library && visibleCount.value < rows.value.length)
const collectionReady = computed(() => !props.library || (inventory.listComplete.value && inventory.checked.value))
function reveal() {
  visibleCount.value += pageSize
}
watch([sentinel, visibleCount], ([element], _, onCleanup) => {
  if (!element || !hasMore.value) return
  if (typeof IntersectionObserver !== 'undefined') {
    const observer = new IntersectionObserver((entries) => {
      if (entries.some(entry => entry.isIntersecting) && hasMore.value) reveal()
    })
    observer.observe(element)
    onCleanup(() => observer.disconnect())
    return
  }
  // Platforms without an observer still reveal rows when scrolling the
  // main panel; no explicit "load more" control is required.
  const root = element.closest('main')
  if (!root) return
  const onScroll = () => {
    if (hasMore.value && element.getBoundingClientRect().top <= root.getBoundingClientRect().bottom) reveal()
  }
  root.addEventListener('scroll', onScroll, { passive: true })
  onCleanup(() => root.removeEventListener('scroll', onScroll))
}, { flush: 'post' })
function play(index: number, shuffled?: boolean) {
  if (!props.sourcePlayback || props.audioBusy || !collectionReady.value || !rows.value[index]) return
  emit('play', catalogPlaybackTracks(rows.value.map(row => row.entry.recording), { localOnly: true }), index, shuffled)
}
</script>

<template>
  <section v-if="!library || rows.length || !collectionReady || inventory.error.value" :class="{ [$style.library]: library }" :data-catalog-layout="library ? undefined : 'artist'" :aria-label="t(library ? 'libraryDownloaded' : 'artistDownloaded')" :aria-busy="library && !collectionReady">
    <header :class="{ [$style['library-header']]: library }">
      <h2 :class="$style.heading">
        {{ t(library ? 'libraryDownloaded' : 'artistDownloaded') }}
      </h2>
      <UiCollectionActions v-if="library && rows.length" caption :playable="sourcePlayback" :busy="audioBusy || !collectionReady" @play="play(0, $event)" />
    </header>
    <div v-if="library && inventory.error.value" role="alert" :class="$style.notice">
      {{ t('downloadListFailed') }}
      <UiButton variant="ghost" @click="inventory.refresh(true)">
        {{ t('downloadsRefresh') }}
      </UiButton>
    </div>
    <UiTrackListSkeleton v-else-if="library && !collectionReady && !rows.length" />
    <p v-else-if="library && !collectionReady" role="status" :class="$style.notice">
      {{ t('downloadsLoading') }}
    </p>
    <template v-if="rows.length">
      <UiCollectionActions v-if="!library" header-target="artist-header-actions" :playable="sourcePlayback" :busy="audioBusy" @play="play(0, $event)" />
      <UiTrackList>
        <li v-for="(row, index) in visibleRows" :key="row.item.recording_id">
          <CatalogRow
            :entry="row.entry" :position="index + 1" :download="row.item" :album-artwork="row.albumArtwork" :local-artwork-only="offline" navigable
            :active="activeRecordingId === row.item.recording_id" :playing="playing" :disabled="audioBusy || !collectionReady"
            :play-label="sourcePlayback ? t('trackPlay', { title: row.entry.recording.title }) : undefined"
            @play="play(index)" @open-artist="$emit('open', $event)"
          >
            <template #actions>
              <TrackDownloadButton
                :title="row.entry.recording.title" :recording-id="row.item.recording_id" :audio="row.item.file_details?.audio" row compact downloaded
                :manage-disabled="!sourcePlayback" @download="$emit('removeDownload', row.item)"
              />
              <PlaybackLikeButton :track="{ kind: 'catalog', recording: row.entry.recording, localOnly: true }" show-unavailable />
            </template>
            <template #menu>
              <TrackMenuButton :target="trackMenuTarget({ kind: 'catalog', recording: row.entry.recording, localOnly: true })" />
            </template>
          </CatalogRow>
        </li>
      </UiTrackList>
      <div v-if="hasMore" ref="sentinel" :class="$style.sentinel" aria-hidden="true" />
    </template>
    <p v-else-if="!library">
      {{ t('artistDownloadedEmpty') }}
    </p>
  </section>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.library {
  padding: var(--space-md);
  min-inline-size: 0;
}

.library-header {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  justify-content: space-between;
  gap: var(--space-sm);
  margin-block-end: var(--space-sm);
}

.library-header .heading {
  margin: 0;
}

.notice {
  color: var(--color-text-secondary);
  margin-block: var(--space-sm);
}

.sentinel {
  block-size: 1px;
}

.heading {
  display: flex;
  align-items: center;
  min-block-size: var(--control-size-compact);
  margin-block: 0 var(--space-sm);

  @include type.text-style(lead);
  @include type.text-weight(bold);
}

@media (width > 46rem) {
  :global(:root[data-ambient-desktop]) .heading {
    min-block-size: 44px;
  }
}
</style>
