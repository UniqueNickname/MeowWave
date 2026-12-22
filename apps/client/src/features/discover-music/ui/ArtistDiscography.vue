<script setup lang="ts">
import type { PlaybackTrack } from '../../../entities/playback-queue'
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { CatalogEntry, CatalogNavigationDestination, DiscoveryAlbum, DiscoveryResult, DownloadItem } from '../../../shared/platform'
import type { DiscographyFilter, DiscographyOrder } from '../model/discographyView'
import type { MetadataRelease } from '../model/unifiedCatalog'
import type { MergeRelease } from '../model/useArtistReleaseMerge'
import type { ArtistReleaseVisibility, ArtistVisibilityScope } from '../model/useArtistReleaseVisibility'
import { Download, Eye, EyeOff } from '@lucide/vue'
import { computed, nextTick, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { CatalogMediaCard } from '../../../entities/catalog-entry'
import { notify, UiAlbumCard, UiButton, UiIconButton, UiMediaGridSkeleton } from '../../../shared/ui'
import { artistReleaseGroups, guestReleaseIds } from '../model/artistReleaseGroups'
import { selectDiscography } from '../model/discographyView'
import { releaseSource } from '../model/releaseSource'
import { useArtistReleaseMerge } from '../model/useArtistReleaseMerge'
import { useArtistReleasePlayback } from "../model/useArtistReleasePlayback"
import ArtistReleaseMergeDialog from './ArtistReleaseMergeDialog.vue'
import DiscographyFilters from './DiscographyFilters.vue'

type Release = { id: string; title: string; type?: string | null; date?: string | null }
  & ({ kind: 'local'; entry: Extract<CatalogEntry, { kind: 'release' }> }
    | { kind: 'discovery'; album: DiscoveryAlbum }
    | { kind: 'metadata'; album: MetadataRelease }
    | { kind: 'hidden' })
const props = defineProps<{
  entries: Release[]
  result: DiscoveryResult
  artistId?: string
  artistKey?: string
  toolbarTarget?: HTMLElement
  toolbarVisible?: boolean
  visibilityScope?: ArtistVisibilityScope
  visibility: ArtistReleaseVisibility
  downloadedCount?: number
  guestRoot?: string
  loading: boolean
  metadataBusy?: boolean
  more?: boolean | 'retry'
  playable?: boolean
  downloadItems?: DownloadItem[]
  artwork: (url?: string | null) => string | undefined
}>()
const emit = defineEmits<{ downloaded: []; open: [destination: CatalogNavigationDestination]; openMetadata: [id: string]; merged: []; more: []; play: [tracks: PlaybackTrack[]] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const releasePlayback = useArtistReleasePlayback(
  () => JSON.stringify([props.artistId, props.artistKey, props.visibilityScope?.profile]),
  props.artwork, () => props.downloadItems ?? [],
  tracks => emit('play', tracks),
  limited => notify.error(t(limited ? 'collectionLimitReached' : 'catalogUnavailable')),
)
function playLabel(entry: Release) {
  return document.documentElement.hasAttribute('data-ambient-desktop') && props.playable && !releasePlayback.busy.value && (entry.kind === 'local' || entry.kind === 'discovery' && navigator.onLine)
    ? t('trackPlay', { title: titleFor(entry) }) : undefined
}
function playRelease(entry: Release) {
  if (entry.kind === 'local' || entry.kind === 'discovery') void releasePlayback.start(entry)
}
const editMode = ref(false)
const filter = ref<DiscographyFilter>('all')
const query = ref('')
const searchExpanded = defineModel<boolean>('searchExpanded', { default: false })
const order = ref<DiscographyOrder>('newest')
let returnFocus: HTMLElement | undefined
const exitEdit = ref<InstanceType<typeof UiButton>>()
const { visibility } = props
const merge = useArtistReleaseMerge(computed(() => props.artistId), () => {
  emit('merged')
  void nextTick(() => exitEdit.value?.$el.focus())
}, {
  choose: (selected, other) => visibility.prefer(
    { id: selected.release_id },
    { id: other.release_id },
  ),
  saved: () => {
    void nextTick(() => exitEdit.value?.$el.focus())
  },
})
const { editing, source, dragging, toggle, pick, startDrag, dragOver, drop } = merge
const personalAvailable = computed(() => {
  const [a, b] = merge.choices.value
  return Boolean(a && b && visibility.canPrefer(a.release_id, b.release_id))
})
const { aliases: visibilityIds, hidden, problem, ready, pending } = visibility
const concealed = computed(() => new Map(hidden.value.map(item => [visibilityIds.value[item.release_id] ?? item.release_id, item])))
function visibilityId(entry: Release) {
  if (entry.kind === 'hidden') return visibilityIds.value[entry.id] ?? entry.id
  const id = providerId(entry)
  return id ? visibilityIds.value[id] : undefined
}
function hiddenRelease(entry: Release) {
  const id = visibilityId(entry)
  return id ? concealed.value.get(id) : undefined
}
const shownEntries = computed(() => props.entries.filter(entry => !hiddenRelease(entry)))
const editEntries = computed<Release[]>(() => {
  const seen = new Set(props.entries.map(visibilityId))
  // Existing personal decisions remain editable even if a provider no longer returns the card.
  const orphaned = [...concealed.value].flatMap(([group, item]): Release[] => seen.has(group) ? [] : [{
    kind: 'hidden', id: item.release_id, title: item.title, type: item.release_type, date: item.release_date,
  }])
  return [...props.entries, ...orphaned]
})
const showDownloaded = computed(() => !editMode.value && Boolean(props.downloadedCount))
const visibilityWaiting = computed(() => Boolean(props.visibilityScope && !ready.value && !problem.value))
const readableEntries = computed(() => props.visibilityScope && !ready.value
  ? shownEntries.value.filter(entry => !providerId(entry))
  : shownEntries.value)
const groups = computed(() => artistReleaseGroups(
  editMode.value ? editEntries.value : readableEntries.value,
  guestReleaseIds(props.result, props.guestRoot), props.result.release_card_aliases,
  entry => entry.kind === 'local' ? entry.entry.release.discovery_id ?? entry.id : entry.id,
))
const albumsById = computed(() => new Map(props.result.albums.map(album => [album.id, album])))
const aliases = computed(() => props.result.release_card_aliases ?? {})
const mergedRepresentatives = computed(() => new Set(Object.values(aliases.value)))
const exactMergeIds = computed(() => props.result.manual_release_merge_ids ?? {})
const manualTitles = computed(() => {
  const names = new Map<string, string>()
  for (const rule of props.result.manual_release_merges ?? []) {
    const representative = aliases.value[rule.retained_title_release_id] ?? rule.retained_title_release_id
    const title = albumsById.value.get(representative)?.title
    if (title) names.set(representative, title)
  }
  return names
})
function providerId(entry: Release) {
  return entry.kind === 'local' ? entry.entry.release.discovery_id : entry.kind === 'discovery' ? entry.id : undefined
}
function sourceFor(entry: Release) {
  if (entry.kind === 'metadata') return t('sources.names.musicbrainz')
  const source = releaseSource(entry.kind === 'hidden' ? entry.id : providerId(entry))
  if (source) return t(`sources.names.${source}`)
  return t(entry.kind === 'local' && !providerId(entry) ? 'releaseEditLocalCatalog' : 'releaseEditUnknownSource')
}
function titleFor(entry: Release) {
  const raw = providerId(entry)
  if (!raw) return entry.title
  const representative = aliases.value[raw] ?? raw
  return manualTitles.value.get(representative)
    ?? (mergedRepresentatives.value.has(representative) ? albumsById.value.get(representative)?.title : undefined)
    ?? entry.title
}
const filters = computed<DiscographyFilter[]>(() => [
  'all', 'artistAlbums', 'artistSingles',
  ...groups.value.filter(group => (group.label === 'artistOtherReleases' || group.label === 'artistGuestReleases') && group.items.length).map(group => group.label),
])
watch(filters, values => { if (!values.includes(filter.value)) filter.value = 'all' })
const selected = computed(() => selectDiscography(groups.value, editMode.value ? 'all' : filter.value,
  editMode.value ? '' : query.value, order.value, titleFor))
const includeDownloaded = computed(() => showDownloaded.value && !query.value.trim() && ['all', 'artistAlbums'].includes(filter.value))
watch([() => props.artistId, () => props.artistKey, () => props.visibilityScope?.artistId, () => props.visibilityScope?.profile], () => {
  filter.value = 'all'
  query.value = ''
  searchExpanded.value = false
  order.value = 'newest'
  editMode.value = false
  if (editing.value) toggle()
})
function localCard(entry: Extract<Release, { kind: 'local' }>) {
  const title = titleFor(entry)
  return title === entry.title ? entry.entry : { ...entry.entry, release: { ...entry.entry.release, title } }
}
function cover(entry: Release) {
  return props.artwork(entry.kind === 'local' ? entry.entry.release.discovery_artwork
    : entry.kind === 'discovery' ? entry.album.artwork : undefined)
}
function candidate(entry: Release): MergeRelease | undefined {
  const raw = providerId(entry)
  if (!raw) return
  const id = exactMergeIds.value[raw] ?? exactMergeIds.value[aliases.value[raw] ?? raw]
  if (id) return { id, title: titleFor(entry), subtitle: subtitle(entry), artwork: cover(entry) }
}
const available = computed(() => !!props.artistId && new Set(props.entries.flatMap(entry => candidate(entry)?.id ?? [])).size >= 2)
function visibilityAction(entry: Release) {
  if (!ready.value) return
  const hiddenItem = hiddenRelease(entry)
  const id = hiddenItem?.release_id ?? (visibilityId(entry) ? providerId(entry) : undefined)
  return id ? { id, title: titleFor(entry), hidden: Boolean(hiddenItem) } : undefined
}
const canManageVisibility = computed(() => ready.value
  && (concealed.value.size > 0 || props.entries.some(entry => visibilityId(entry))))
const canEditReleases = computed(() => !visibilityWaiting.value && !editMode.value
  && Boolean(available.value || canManageVisibility.value))
function openReleaseEdit() {
  if (!canEditReleases.value) return
  returnFocus = document.activeElement instanceof HTMLElement ? document.activeElement : undefined
  searchExpanded.value = false
  editMode.value = true
  if (available.value) toggle()
  void nextTick(() => exitEdit.value?.$el.focus())
}
function closeReleaseEdit() {
  if (pending.value || merge.saving.value) return
  if (editing.value) toggle()
  editMode.value = false
  returnFocus?.focus()
}
async function changeVisibility(event: MouseEvent, release: NonNullable<ReturnType<typeof visibilityAction>>) {
  const button = event.currentTarget
  await visibility.change(release, !release.hidden)
  await nextTick()
  if (!editMode.value) return
  if (button instanceof HTMLElement && button.isConnected) button.focus()
  else exitEdit.value?.$el.focus()
}
defineExpose({ canEditReleases, openReleaseEdit, editMode })
function needsDate(entry: Release) {
  return Boolean(entry.date && props.entries.some(other => other !== entry && other.title === entry.title
    && other.type === entry.type && other.date?.slice(0, 4) === entry.date?.slice(0, 4)))
}
function subtitle(entry: { type?: string | null; date?: string | null }) {
  const kind = entry.type === 'single' ? 'releaseSingle' : entry.type === 'ep' ? 'releaseEp'
    : entry.type === 'album' ? 'trackListAlbum' : 'catalogRelease'
  return [entry.date?.slice(0, 4), t(kind)].filter(Boolean).join(' · ')
}
function releaseClick(entry: Release) {
  if (entry.kind === 'discovery') emit('open', { kind: 'discovery', scope: 'release', id: entry.id, title: titleFor(entry), artwork: cover(entry) })
  else if (entry.kind === 'metadata') emit('openMetadata', entry.id)
}
function pickByKey(event: KeyboardEvent, option?: MergeRelease) {
  if (!option) return
  event.preventDefault()
  pick(option)
}
</script>

<template>
  <div>
    <UiMediaGridSkeleton v-if="(visibilityWaiting && !problem) || (loading && !entries.length)" :title="t('artistDiscography')" :cards="12" />
    <div v-if="editMode" :class="$style.controls">
      <UiButton ref="exitEdit" variant="ghost" :disabled="Boolean(pending)" @click="closeReleaseEdit">
        {{ t('releaseMergeExitMode') }}
      </UiButton>
      <p v-if="editing" role="status">
        {{ source ? t('releaseMergePickTarget', { title: source.title }) : t('releaseMergeInstructions') }}
      </p>
      <p v-if="problem && ready" role="alert">
        {{ t('releaseVisibilityFailed') }}
      </p>
    </div>
    <UiButton v-if="problem && !ready" variant="ghost" @click="visibility.load">
      {{ t('releaseVisibilityFailed') }}
    </UiButton>
    <Teleport v-if="!editMode && toolbarVisible" :to="toolbarTarget ?? 'body'" :disabled="!toolbarTarget">
      <DiscographyFilters v-model:filter="filter" v-model:query="query" v-model:order="order" v-model:expanded="searchExpanded" :filters="filters" />
    </Teleport>
    <div
      :class="$style.grid"
      role="region" :aria-label="t(filter === 'all' || editMode ? 'artistDiscography' : filter)" data-discography-grid
    >
      <UiAlbumCard v-if="includeDownloaded" id="artist-downloaded-card" :title="t('artistDownloaded')" fallback-gradient @open="$emit('downloaded')">
        <template #fallback>
          <Download :size="36" aria-hidden="true" />
        </template>
      </UiAlbumCard>
      <div v-for="{ entry, group } in visibilityWaiting && !showDownloaded ? [] : selected" :key="`${entry.kind}:${entry.id}`" :data-release-group="group">
        <template v-if="editMode">
          <div v-for="action in [visibilityAction(entry)]" :key="action ? 'visibility' : 'card'" :class="$style['edit-slot']">
            <div
              v-for="option in [editing ? candidate(entry) : undefined]" :key="option?.id ?? entry.id"
              :role="option ? 'button' : undefined" :tabindex="option ? 0 : undefined"
              :aria-pressed="option ? source?.id === option.id : undefined"
              :class="[$style['edit-card'], { [$style.draggable]: option, [$style.selected]: option && source?.id === option.id, [$style.concealed]: action?.hidden }]"
              :draggable="Boolean(option)" :data-release-edit="option?.id"
              @click="option && pick(option)" @keydown.enter="pickByKey($event, option)"
              @keydown.space="pickByKey($event, option)"
              @dragstart="option && startDrag($event, option)" @dragend="dragging = undefined"
              @dragover="option && dragOver($event, option)" @drop="option && drop($event, option)"
            >
              <UiAlbumCard :title="titleFor(entry)" :subtitle="subtitle(entry)" :artwork="cover(entry)" :interactive="false" />
              <p :class="$style.source" :title="sourceFor(entry)">
                {{ sourceFor(entry) }}
              </p>
            </div>
            <UiIconButton
              v-if="action" compact
              :class="[$style.eye, action.hidden ? $style['eye-hidden'] : $style['eye-visible']]"
              :label="t(action.hidden ? 'releaseVisibilityRestoreTitle' : 'releaseVisibilityHideTitle', { title: action.title })"
              :disabled="Boolean(pending)" :busy="pending === action.id" @click="changeVisibility($event, action)"
            >
              <component :is="action.hidden ? EyeOff : Eye" :size="20" aria-hidden="true" />
            </UiIconButton>
          </div>
        </template>
        <CatalogMediaCard v-else-if="entry.kind === 'local'" :entry="localCard(entry)" discography :release-date="needsDate(entry)" :play-label="playLabel(entry)" @play="playRelease(entry)" @open="$emit('open', $event)" />
        <UiAlbumCard
          v-else :title="titleFor(entry)" :subtitle="subtitle(entry)" :artwork="cover(entry)"
          :disabled="entry.kind === 'metadata' && metadataBusy" :play-label="playLabel(entry)" @play="playRelease(entry)" @open="releaseClick(entry)"
        />
        <p v-if="group === 'artistGuestReleases'" :class="$style['group-label']">
          {{ t(group) }}
        </p>
      </div>
    </div>
    <p v-if="!loading && !visibilityWaiting && !selected.length && !includeDownloaded" :class="$style.empty" role="status">
      {{ t('discographyEmpty') }}
    </p>
    <UiButton v-if="!editMode && more" id="discography-more" :class="$style.more" variant="ghost" :disabled="loading" @click="$emit('more')">
      {{ t(more === 'retry' ? 'authRetry' : 'discographyLoadMore') }}
    </UiButton>
    <ArtistReleaseMergeDialog :merge="merge" :artwork="artwork" :personal-available="personalAvailable" />
  </div>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.controls {
  display: flex;
  flex-wrap: wrap;
  gap: var(--space-sm);
  align-items: center;
}

.controls p {
  margin: 0;
  color: var(--color-text-secondary);

  @include type.text-style(secondary);
}


.grid {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(min(100%, var(--media-card-width)), 1fr));
  gap: var(--space-sm) var(--media-card-gap);

  --media-card-padding: 0;
  --media-card-vertical-gap: 0.125rem;

  align-items: start;
}

.more {
  display: flex;
  margin: var(--space-md) auto 0;
}

.grid > div {
  min-inline-size: 0;
}

.group-label, .empty {
  margin: var(--space-xs);
  color: var(--color-text-muted);

  @include type.text-style(compact);
}

.edit-card {
  min-inline-size: 0;
  border-radius: var(--radius-control);
}

.source {
  padding-inline: var(--space-xs);
  margin: 0;
  overflow: hidden;
  color: var(--color-text-secondary);
  text-overflow: ellipsis;
  white-space: nowrap;

  @include type.text-style(secondary);
}

.edit-slot {
  position: relative;
  min-inline-size: 0;
}

.draggable {
  cursor: grab;
  user-select: none;
}

.concealed {
  opacity: 0.55;
}

.eye {
  position: absolute;
  inset-block-start: var(--space-sm);
  inset-inline-end: var(--space-sm);
  border: var(--border-width) solid var(--color-border);
  background: var(--color-surface);
}

.eye:hover:enabled {
  background: var(--color-elevated);
}

.eye-visible, .eye-visible:hover:enabled {
  color: var(--color-positive);
}

.eye-hidden, .eye-hidden:hover:enabled {
  color: var(--color-negative);
}

.edit-card:focus-visible, .selected {
  outline: 2px solid var(--color-accent);
  outline-offset: -2px;
}

.draggable img {
  pointer-events: none;
}

@media (prefers-reduced-motion: no-preference) {
  .draggable {
    animation: release-edit-nudge 430ms ease-in-out 2;
  }

  .draggable:focus-within, .selected {
    animation: none;
  }
}

@keyframes release-edit-nudge {
  0%, 100% {
    transform: rotate(0);
  }

  30% {
    transform: rotate(-1deg);
  }

  70% {
    transform: rotate(1deg);
  }
}

@media (width > 46rem) {
  :global(:root[data-ambient-desktop]) .grid {
    grid-template-columns: repeat(auto-fill, minmax(min(100%, var(--media-card-width)), var(--media-card-width)));
    gap: 10px var(--media-card-gap);
  }

  :global(:root[data-ambient-desktop]) .grid > div {
    min-block-size: 214px;
  }
}
</style>
