<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { CatalogEntry, CatalogNavigationDestination, DiscoveryAlbum, DiscoveryResult } from '../../../shared/platform'
import type { MetadataRelease } from '../model/unifiedCatalog'
import type { MergeRelease } from '../model/useArtistReleaseMerge'
import { computed, nextTick, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { CatalogMediaCard } from '../../../entities/catalog-entry'
import { UiAlbumCard, UiButton, UiMediaGrid, UiMediaGridSkeleton } from '../../../shared/ui'
import { artistReleaseGroups, guestReleaseIds } from '../model/artistReleaseGroups'
import { useArtistReleaseMerge } from '../model/useArtistReleaseMerge'
import { useArtistReleaseVisibility } from '../model/useArtistReleaseVisibility'
import ArtistReleaseMergeDialog from './ArtistReleaseMergeDialog.vue'
import ArtistReleaseVisibility from './ArtistReleaseVisibility.vue'

type Release = { id: string; title: string; type?: string | null; date?: string | null }
  & ({ kind: 'local'; entry: Extract<CatalogEntry, { kind: 'release' }> }
    | { kind: 'discovery'; album: DiscoveryAlbum }
    | { kind: 'metadata'; album: MetadataRelease })
const props = defineProps<{
  entries: Release[]
  result: DiscoveryResult
  artistId?: string
  visibilityScope?: { artistId: string; profile: string }
  guestRoot?: string
  loading: boolean
  metadataBusy?: boolean
  artwork: (url?: string | null) => string | undefined
}>()
const emit = defineEmits<{ open: [destination: CatalogNavigationDestination]; openMetadata: [id: string]; merged: [] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const notice = ref<HTMLElement>()
const merged = ref(false)
watch(() => props.artistId, () => { merged.value = false })
const merge = useArtistReleaseMerge(computed(() => props.artistId), () => {
  merged.value = true
  emit('merged')
  void nextTick(() => notice.value?.focus())
})
const { editing, source, dragging, toggle, pick, startDrag, dragOver, drop } = merge
const managing = ref(false)
const visibility = useArtistReleaseVisibility(computed(() => props.visibilityScope))
const { aliases: visibilityIds, hidden, status: visibilityStatus, problem, ready, pending } = visibility
const visibilityLabel = computed(() => visibilityStatus.value
  ? t(visibilityStatus.value.hidden ? 'releaseVisibilityHiddenStatus' : 'releaseVisibilityRestoredStatus', { title: visibilityStatus.value.title })
  : undefined)
watch(() => props.visibilityScope, () => { managing.value = false })
watch(() => props.result, () => { void visibility.load() })
const hiddenGroups = computed(() => new Set(hidden.value.map(item => visibilityIds.value[item.release_id] ?? item.release_id)))
function visibilityId(entry: Release) {
  const id = providerId(entry)
  return id ? visibilityIds.value[id] : undefined
}
const shownEntries = computed(() => props.entries.filter(entry => {
  const id = visibilityId(entry)
  return !id || !hiddenGroups.value.has(id)
}))
const editions = computed(() => {
  const visible = new Map<string, { id: string; title: string; subtitle?: string; artwork?: string; hidden: boolean }>()
  for (const entry of shownEntries.value) {
    const id = providerId(entry)
    const root = visibilityId(entry)
    if (id && root && !visible.has(root)) visible.set(root, { id, title: titleFor(entry), subtitle: subtitle(entry, true), artwork: cover(entry), hidden: false })
  }
  const concealed = new Map<string, { id: string; title: string; subtitle: string; artwork?: string; hidden: boolean }>()
  for (const item of hidden.value) {
    const root = visibilityIds.value[item.release_id] ?? item.release_id
    if (concealed.has(root)) continue
    const matching = props.entries.find(entry => visibilityId(entry) === root)
    concealed.set(root, {
      id: item.release_id, title: item.title, subtitle: subtitle({ type: item.release_type, date: item.release_date }, true),
      artwork: matching ? cover(matching) : undefined, hidden: true,
    })
  }
  return [...visible.values(), ...concealed.values()]
})
const visibilityWaiting = computed(() => Boolean(props.visibilityScope && !ready.value))
const groups = computed(() => artistReleaseGroups(shownEntries.value, guestReleaseIds(props.result, props.guestRoot), props.result.release_card_aliases,
  entry => entry.kind === 'local' ? entry.entry.release.discovery_id ?? entry.id : entry.id))
const albumsById = computed(() => new Map(props.result.albums.map(album => [album.id, album])))
const aliases = computed(() => props.result.release_card_aliases ?? {})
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
function titleFor(entry: Release) {
  const raw = providerId(entry)
  return (raw && manualTitles.value.get(aliases.value[raw] ?? raw)) || entry.title
}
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
const available = computed(() => !!props.artistId && new Set(shownEntries.value.flatMap(entry => candidate(entry)?.id ?? [])).size >= 2)
const canEditReleases = computed(() => !visibilityWaiting.value && available.value && !editing.value && !pending.value)
const canManageVisibility = computed(() => ready.value && editions.value.length > 0 && !managing.value && !merge.pair.value)
const exitEdit = ref<InstanceType<typeof UiButton>>()
const exitVisibility = ref<InstanceType<typeof UiButton>>()
function openReleaseEdit() {
  if (!canEditReleases.value) return
  managing.value = false
  toggle()
  void nextTick(() => exitEdit.value?.$el.focus())
}
function openReleaseVisibility() {
  if (!canManageVisibility.value) return
  if (editing.value) toggle()
  managing.value = true
  void nextTick(() => exitVisibility.value?.$el.focus())
}
defineExpose({ canEditReleases, canManageVisibility, openReleaseEdit, openReleaseVisibility })
function needsDate(entry: Release) {
  return Boolean(entry.date && props.entries.some(other => other !== entry && other.title === entry.title
    && other.type === entry.type && other.date?.slice(0, 4) === entry.date?.slice(0, 4)))
}
function subtitle(entry: { type?: string | null; date?: string | null }, fullDate = false) {
  const kind = entry.type === 'single' ? 'releaseSingle' : entry.type === 'ep' ? 'releaseEp'
    : entry.type === 'album' ? 'trackListAlbum' : 'catalogRelease'
  return [fullDate ? entry.date : entry.date?.slice(0, 4), t(kind)].filter(Boolean).join(' · ')
}
function releaseClick(entry: Release) {
  if (entry.kind === 'discovery') emit('open', { kind: 'discovery', scope: 'release', id: entry.id, title: titleFor(entry), artwork: cover(entry) })
  else if (entry.kind === 'metadata') emit('openMetadata', entry.id)
}
function editKey(event: KeyboardEvent) {
  if (event.key === 'Escape' && editing.value && !merge.pair.value) {
    event.preventDefault()
    toggle()
  }
}
</script>

<template>
  <div @keydown="editKey">
    <UiMediaGridSkeleton v-if="(visibilityWaiting && !problem) || (loading && !entries.length)" :title="t('artistAlbums')" />
    <div v-if="editing" :class="$style.controls">
      <UiButton ref="exitEdit" variant="ghost" @click="toggle">
        {{ t('releaseMergeExitMode') }}
      </UiButton>
      <p role="status">
        {{ source ? t('releaseMergePickTarget', { title: source.title }) : t('releaseMergeInstructions') }}
      </p>
    </div>
    <div v-if="!editing && ready && (managing || hiddenGroups.size)" :class="$style.controls">
      <UiButton v-if="managing" ref="exitVisibility" variant="ghost" :disabled="Boolean(pending)" @click="managing = false">
        {{ t('releaseVisibilityDone') }}
      </UiButton>
      <span v-if="!managing && hiddenGroups.size">{{ t('releaseVisibilityHidden', { count: hiddenGroups.size }) }}</span>
    </div>
    <UiButton v-if="!editing && problem && !ready" variant="ghost" @click="visibility.load">
      {{ t('releaseVisibilityFailed') }}
    </UiButton>
    <ArtistReleaseVisibility
      v-if="managing && !editing" :editions="editions" :pending-id="pending"
      :status="visibilityLabel" :problem="problem" @change="visibility.change"
    />
    <p v-if="merged" ref="notice" tabindex="-1" role="status" :class="$style.notice">
      {{ t('releaseMergeSaved') }}
    </p>
    <template v-for="group in managing || visibilityWaiting ? [] : groups" :key="group.label">
      <UiMediaGrid v-if="group.items.length" :title="t(group.label)" :count="group.items.length">
        <template v-for="entry in group.items" :key="`${entry.kind}:${entry.id}`">
          <template v-if="editing">
            <div
              v-for="option in [candidate(entry)]" :key="option?.id ?? entry.id"
              role="button" :tabindex="option ? 0 : -1" :aria-disabled="!option"
              :aria-pressed="Boolean(option && source?.id === option.id)" :class="[$style['edit-card'], { [$style.selected]: option && source?.id === option.id }]"
              :draggable="Boolean(option)" :data-release-edit="option?.id"
              @click="option && pick(option)" @keydown.enter.prevent="option && pick(option)" @keydown.space.prevent="option && pick(option)"
              @dragstart="option && startDrag($event, option)" @dragend="dragging = undefined"
              @dragover="option && dragOver($event, option)" @drop="option && drop($event, option)"
            >
              <UiAlbumCard
                :title="titleFor(entry)" :subtitle="subtitle(entry)" :artwork="cover(entry)"
                :interactive="false"
              />
            </div>
          </template>
          <CatalogMediaCard v-else-if="entry.kind === 'local'" :entry="localCard(entry)" discography :release-date="needsDate(entry)" @open="$emit('open', $event)" />
          <UiAlbumCard
            v-else :title="titleFor(entry)" :subtitle="subtitle(entry)" :artwork="cover(entry)"
            :disabled="entry.kind === 'metadata' && metadataBusy" @open="releaseClick(entry)"
          />
        </template>
      </UiMediaGrid>
    </template>
    <ArtistReleaseMergeDialog :merge="merge" :artwork="artwork" />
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

.controls p, .notice {
  margin: 0;
  color: var(--color-text-secondary);

  @include type.text-style(secondary);
}


.edit-card {
  min-inline-size: 0;
  border-radius: var(--radius-control);
  cursor: grab;
  user-select: none;
}

.edit-card:focus-visible, .selected {
  outline: 2px solid var(--color-accent);
  outline-offset: -2px;
}

.edit-card[aria-disabled="true"] {
  opacity: 0.65;
  cursor: default;
}

.edit-card :deep(img) {
  pointer-events: none;
}
</style>
