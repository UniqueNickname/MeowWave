<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { AlbumEdition, AlbumState, ArtistCandidate, ArtistState, CatalogArtworkTarget, CatalogDestination, CatalogView, DiscoveryDestination, Playlist } from '../../../shared/platform'
import type { WorkspaceSection } from '../model/section'
import type { AlbumEditorTarget } from '../model/useAlbumEditor'
import type { RecordingEditorTarget } from '../model/useRecordingEditor'
import { Disc3, Heart, ListMusic, UserRound, UserRoundPlus } from '@lucide/vue'
import { computed, nextTick, onMounted, onUnmounted, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { isNativeApp, readArtistProfile, readArtworkOverride, resolveArtworkTarget } from '../../../shared/platform'
import { readCatalogArtwork } from '../../../shared/platform/catalog'
import { readDiscoveryArtwork } from '../../../shared/platform/discovery'
import { notify, UiButton, UiCollectionHeader, UiDisclosure } from '../../../shared/ui'
import { homeGreetingKey } from '../model/homeGreeting'
import CatalogAlbumEditor from './CatalogAlbumEditor.vue'
import CatalogArtistEditor from './CatalogArtistEditor.vue'
import CatalogArtworkEditor from './CatalogArtworkEditor.vue'
import CatalogRecordingEditor from './CatalogRecordingEditor.vue'

const props = defineProps<{ section: WorkspaceSection; view: CatalogView; playlist?: Playlist; collectionSubtitle?: string; collectionArtists?: (CatalogDestination | DiscoveryDestination)[]; playlistArtwork?: string | null; username?: string; titleOverride?: string; editArtwork?: boolean; artworkProfile?: string; artworkOffline?: boolean; artistRevision?: number }>()
const emit = defineEmits<{ openArtist: [destination: CatalogDestination | DiscoveryDestination]; artistChanged: []; openAlbum: [destination: CatalogDestination]; recordingSaved: [] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const heading = ref<HTMLElement>()
const greeting = ref(homeGreetingKey(new Date()))
let greetingTimer: ReturnType<typeof setInterval> | undefined
onMounted(() => {
  greetingTimer = setInterval(() => { greeting.value = homeGreetingKey(new Date()) }, 30_000)
})
onUnmounted(() => clearInterval(greetingTimer))

const linkedArtwork = ref<string | null>(null)
const artistProfile = ref<Awaited<ReturnType<typeof readArtistProfile>>>()
const featured = computed(() => props.section === 'catalog' && (Boolean(props.playlist) || ['artist', 'release', 'liked', 'discovery'].includes(props.view.kind) || !!linkedArtwork.value))
const artist = computed(() => !props.playlist && (props.view.kind === 'artist' || ((props.view.kind === 'discovery' || props.view.kind === 'local_entity') && props.view.scope === 'artist')))
const title = computed(() => {
  if (props.titleOverride) return props.titleOverride
  if (props.section === 'source-settings') return t('sources.title')
  if (props.section === 'radio') return t('radioTitle')
  if (props.section === 'history') return t('historyRecentCollections')
  if (props.section === 'frequent') return t('historyFrequentCollections')
  if (props.section === 'library') return t('library')
  if (props.section === 'library-playlists') return t('libraryPlaylists')
  if (props.section === 'library-albums') return t('libraryAlbums')
  if (props.section === 'library-artists') return t('libraryArtists')
  if (props.section === 'catalog') {
    if (props.playlist) return props.playlist.title
    if (props.view.kind === 'recent' && props.username) return t(greeting.value, { username: props.username })
    if (artist.value && artistProfile.value?.name) return artistProfile.value.name
    if ('title' in props.view) return props.view.title
  }
  if (props.section === 'recommendation-settings') return t('recAdmin.title')
  return t(props.section === 'account' ? 'settingsAccount' : props.section === 'general-settings' ? 'settingsGeneral' : props.section === 'storage-settings' ? 'settingsStorage' : props.section === 'settings' ? 'settings' : props.section === 'import' ? 'importTitle' : props.section === 'downloads' ? 'downloadsTitle' : props.view.kind === 'search' ? 'catalogResults' : props.view.kind === 'liked' ? 'libraryLikedTracks' : 'home')
})
const label = computed(() => {
  if (props.section === 'catalog' && props.view.kind === 'local_entity') {
    return t(props.view.scope === 'artist' ? 'catalogArtist' : props.view.scope === 'release' ? 'trackListAlbum' : 'catalogRecordings')
  }
  if (!featured.value) return undefined
  if (props.playlist) return t('collectionPlaylist')
  if (artist.value) return t('catalogArtist')
  if (props.view.kind === 'release' || props.view.kind === 'discovery') return t('trackListAlbum')
  return t('library')
})
const subtitle = computed(() => {
  if (props.section !== 'catalog') return undefined
  if (!props.playlist) return props.view.kind === 'local_entity' ? props.view.year : props.collectionSubtitle
  return [props.username, props.collectionSubtitle || t('playlistItemCount', { count: props.playlist.item_count })].filter(Boolean).join(' · ')
})
const albumArtists = computed(() => props.section === 'catalog' && !props.playlist
  && (props.view.kind === 'release' || (props.view.kind === 'discovery' && props.view.scope === 'release'))
  ? props.collectionArtists ?? [] : [])
const fallback = computed(() => props.playlist ? ListMusic : artist.value ? UserRound : props.view.kind === 'liked' ? Heart : Disc3)
const artwork = ref<string | null>(null)
const catalogOverride = ref<{ artwork: string | null; locked: boolean }>()
const displayedArtwork = computed(() => {
  if (props.playlist) return props.playlistArtwork
  const view = props.view
  if (view.kind === 'local_entity') return linkedArtwork.value
  if (catalogOverride.value?.artwork || catalogOverride.value?.locked) return catalogOverride.value.artwork
  if (view.kind !== 'discovery') return artwork.value
  if (view.scope === 'artist' && isNativeApp() && !view.artworkResolved && !view.artwork?.startsWith('data:image/')) return undefined
  return view.artwork
})
watch(() => props.view.kind === 'local_entity' ? props.view.linkedArtist?.artwork : undefined, (url, _, onCleanup) => {
  linkedArtwork.value = null
  if (!url) return
  if (url.startsWith('data:image/')) {
    linkedArtwork.value = url
    return
  }
  let current = true
  onCleanup(() => { current = false })
  void readDiscoveryArtwork(url, true).then((data) => {
    if (current) linkedArtwork.value = data
  }).catch(() => { /* leave the readable compact header without artwork */ })
}, { immediate: true })
const linkedTarget = ref<CatalogArtworkTarget>()
watch([() => props.view, () => props.artworkProfile, () => props.artworkOffline], ([view], _, onCleanup) => {
  linkedTarget.value = undefined
  if (view.kind !== 'discovery' || !isNativeApp()) return
  let current = true
  onCleanup(() => { current = false })
  void resolveArtworkTarget(view.scope, view.id, Boolean(props.artworkOffline)).then((id) => {
    if (current && id) linkedTarget.value = { kind: view.scope, id }
  }).catch(() => { /* an unlinked provider page has no editable catalog artwork */ })
}, { immediate: true, flush: 'sync' })
const artworkTarget = computed<CatalogArtworkTarget | undefined>(() => {
  const view = props.view
  if (props.section !== 'catalog' || props.playlist) return undefined
  if (view.kind === 'discovery') return linkedTarget.value
  return view.kind === 'artist' || view.kind === 'release' ? { kind: view.kind, id: view.id } : undefined
})
const artistTarget = computed(() => artworkTarget.value?.kind === 'artist' ? artworkTarget.value.id : undefined)
const artistEditor = ref<{ id?: string }>()
const albumEditor = ref<AlbumEditorTarget>()
const recordingEditor = ref<RecordingEditorTarget>()
const recordingArtworkTarget = ref<CatalogArtworkTarget>()
const recordingArtworkEditor = ref<InstanceType<typeof CatalogArtworkEditor>>()
async function openRecordingArtwork(id: string) {
  if (!props.editArtwork) return
  recordingArtworkTarget.value = { kind: 'recording', id }
  await nextTick()
  if (recordingArtworkTarget.value?.id === id && props.editArtwork) recordingArtworkEditor.value?.show()
}
watch([() => 'id' in props.view ? props.view.id : props.view.kind, () => props.section, () => props.artworkProfile, () => props.editArtwork], () => {
  recordingEditor.value = undefined
  recordingArtworkTarget.value = undefined
}, { flush: 'sync' })

function openRecordingEditor(id: string) {
  if (props.editArtwork) recordingEditor.value = { id }
}

function createRecording() {
  if (props.editArtwork && props.view.kind === 'release') recordingEditor.value = { releaseId: props.view.id, artists: props.view.artistCredits }
}

function finishRecording() {
  recordingEditor.value = undefined
  notify.success(t('recordingEditor.saved'))
  emit('recordingSaved')
}
const canCreateAlbum = computed(() => props.editArtwork && props.section === 'library-albums')
watch([() => props.view.kind === 'release' ? props.view.id : props.view.kind, () => props.section, () => props.artworkProfile, () => props.editArtwork], () => {
  albumEditor.value = undefined
}, { flush: 'sync' })

function showAlbumEditor() {
  if (props.view.kind === 'release' && props.editArtwork) albumEditor.value = { id: props.view.id }
}

function albumSaved(state: AlbumState<AlbumEdition>) {
  albumEditor.value = undefined
  emit('openAlbum', { kind: 'release', id: state.id, title: state.entity.title, groupId: state.entity.group_id })
}
const canCreateArtist = computed(() => props.editArtwork && props.section === 'library-artists')
watch([artistTarget, () => props.artworkProfile, () => props.artworkOffline, () => props.artistRevision], ([id, profile], previous, onCleanup) => {
  if (artistProfile.value?.id !== id || profile !== previous?.[1]) artistProfile.value = undefined
  if (!id || !isNativeApp()) return
  let current = true
  onCleanup(() => { current = false })
  void readArtistProfile(id, Boolean(props.artworkOffline)).then((profile) => {
    if (current && profile?.id === id) artistProfile.value = profile
  }).catch(() => { /* existing route title remains the offline fallback */ })
}, { immediate: true, flush: 'sync' })

watch([artistTarget, () => props.section, () => props.artworkProfile, () => props.editArtwork], () => {
  artistEditor.value = undefined
})

function showArtistEditor() {
  if (artistTarget.value && props.editArtwork) artistEditor.value = { id: artistTarget.value }
}

function goToArtist(candidate: Pick<ArtistCandidate, 'id' | 'name' | 'display_name'>) {
  artistEditor.value = undefined
  emit('openArtist', { kind: 'artist', id: candidate.id, title: candidate.display_name || candidate.name })
}

function artistSaved(state: ArtistState) {
  artistEditor.value = undefined
  if (artistTarget.value === state.id) {
    artistProfile.value = {
      id: state.id, name: state.entity.display_name || state.entity.name,
      biography: state.entity.biography ?? undefined, language: state.entity.language ?? undefined,
    }
  } else goToArtist({ id: state.id, name: state.entity.name, display_name: state.entity.display_name ?? null })
  emit('artistChanged')
}

const artworkEditor = ref<InstanceType<typeof CatalogArtworkEditor>>()
const canEditArtwork = computed(() => Boolean(props.editArtwork && artworkTarget.value))
defineExpose({
  focus: () => heading.value?.focus({ preventScroll: true }),
  canEditArtwork,
  openArtistEditor: showArtistEditor,
  openAlbumEditor: showAlbumEditor,
  openRecordingEditor,
  openRecordingArtwork,
  createRecording,
  openArtworkEditor: () => { if (canEditArtwork.value) artworkEditor.value?.show() },
})
const artworkRevision = ref(0)
watch([artworkTarget, artworkRevision, () => props.artworkProfile, () => props.artworkOffline], ([target], _, onCleanup) => {
  catalogOverride.value = undefined
  if (!target || props.view.kind === 'release' || !isNativeApp()) return
  let current = true
  onCleanup(() => { current = false })
  void readArtworkOverride(target, Boolean(props.artworkOffline), true).then((result) => {
    if (current) catalogOverride.value = result
  }).catch(() => { /* retain the usual artwork path if the override cannot be read */ })
}, { immediate: true, flush: 'sync' })
const releaseId = computed(() => props.section === 'catalog' && !props.playlist && props.view.kind === 'release' ? props.view.id : undefined)
watch([releaseId, artworkRevision, () => props.artworkProfile, () => props.artworkOffline], ([id], _, onCleanup) => {
  artwork.value = null
  if (!id) return
  let current = true
  onCleanup(() => { current = false })
  void readCatalogArtwork('release', id, true, Boolean(props.artworkOffline)).then((value) => {
    if (current) artwork.value = value
  }).catch(() => { /* artwork is optional */ })
}, { immediate: true })
</script>

<template>
  <UiCollectionHeader :featured="featured" :banner="artist" :tint-from-artwork="artist" :artwork="displayedArtwork" :label="label" :subtitle="albumArtists.length ? undefined : subtitle" :fallback-gradient="!playlist && view.kind === 'liked'">
    <template #fallback>
      <component :is="fallback" :size="48" />
    </template>
    <h1 id="workspace-heading" ref="heading" :class="view.kind === 'local_entity' && !linkedArtwork && $style['local-title']" tabindex="-1">
      {{ title }}
    </h1>
    <template v-if="albumArtists.length" #details>
      <template v-for="(destination, index) in albumArtists" :key="`${destination.kind}:${destination.id}`">
        <span v-if="index">, </span>
        <button type="button" :class="$style['artist-link']" data-album-artist @click="$emit('openArtist', destination)">
          {{ destination.title }}
        </button>
      </template>
      <span v-if="subtitle"> · {{ subtitle }}</span>
    </template>
    <p v-if="playlist?.description && section === 'catalog'" id="playlist-current-description" :class="$style.description">
      {{ playlist.description }}
    </p>
    <UiButton v-if="canCreateArtist" type="button" variant="primary" @click="artistEditor = {}">
      <UserRoundPlus :size="19" aria-hidden="true" /> {{ t('artistEditor.create') }}
    </UiButton>
    <UiButton v-if="canCreateAlbum" type="button" variant="primary" @click="albumEditor = {}">
      <Disc3 :size="19" aria-hidden="true" /> {{ t('albumEditor.create') }}
    </UiButton>
    <UiDisclosure v-if="artistProfile?.biography" compact :label="t('artistEditor.biography')">
      <p :class="$style.description" :lang="artistProfile.language ?? undefined">
        {{ artistProfile.biography }}
      </p>
    </UiDisclosure>
  </UiCollectionHeader>
  <CatalogArtistEditor
    v-if="artistEditor && editArtwork" :key="artistEditor.id ?? 'new-artist'" :artist-id="artistEditor.id" :artwork="canEditArtwork"
    @saved="artistSaved" @close="artistEditor = undefined" @open-artist="goToArtist"
    @artwork="artistEditor = undefined; artworkEditor?.show()"
  />
  <CatalogAlbumEditor
    v-if="albumEditor && editArtwork" :key="`${albumEditor.id ?? 'new'}:${albumEditor.newEdition ?? false}`" :target="albumEditor"
    @saved="albumSaved" @close="albumEditor = undefined" @next-edition="id => albumEditor = { id, newEdition: true }"
    @artwork="albumEditor = undefined; artworkEditor?.show()"
  />
  <CatalogRecordingEditor
    v-if="recordingEditor && editArtwork" :key="recordingEditor.id ?? recordingEditor.releaseId" :target="recordingEditor"
    @saved="finishRecording" @close="recordingEditor = undefined"
  />
  <CatalogArtworkEditor
    v-if="recordingArtworkTarget && editArtwork" ref="recordingArtworkEditor"
    :key="recordingArtworkTarget.id" :target="recordingArtworkTarget"
  />
  <CatalogArtworkEditor
    v-if="canEditArtwork && artworkTarget" ref="artworkEditor"
    :key="`${artworkProfile}:${artworkTarget.kind}:${artworkTarget.id}`"
    :target="artworkTarget" @updated="artworkRevision++"
  />
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.local-title[tabindex] {
  @include type.text-heading(workspace-title);
}

.description {
  margin: 0;
  overflow-wrap: anywhere;
  white-space: pre-wrap;

  @include type.text-style(secondary);
}

.artist-link {
  padding: 0;
  border: 0;
  background: transparent;
  color: inherit;

  @include type.text-inherit;

  cursor: pointer;
}

.artist-link:hover, .artist-link:focus-visible {
  @include type.text-underline;
}
</style>
