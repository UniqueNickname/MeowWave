<script setup lang="ts">
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { CatalogArtworkTarget, CatalogDestination, CatalogView, DiscoveryDestination, Playlist } from '../../../shared/platform'
import type { WorkspaceSection } from '../model/section'
import { Disc3, Heart, ListMusic, UserRound, UserRoundPlus } from '@lucide/vue'
import { computed, onMounted, onUnmounted, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { isNativeApp, readArtistProfile, readArtworkOverride, resolveArtworkTarget } from '../../../shared/platform'
import { readCatalogArtwork } from '../../../shared/platform/catalog'
import { UiButton, UiCollectionHeader, UiDisclosure } from '../../../shared/ui'
import { homeGreetingKey } from '../model/homeGreeting'
import { catalogEditorNavigation } from '../model/useCatalogEditorNavigation'
import CatalogArtworkEditor from './CatalogArtworkEditor.vue'

const props = defineProps<{ section: WorkspaceSection; view: CatalogView; playlist?: Playlist; collectionSubtitle?: string; collectionArtists?: (CatalogDestination | DiscoveryDestination)[]; playlistArtwork?: string | null; username?: string; titleOverride?: string; editArtwork?: boolean; artworkProfile?: string; artworkOffline?: boolean; artistRevision?: number; hideHeading?: boolean }>()
defineEmits<{ openArtist: [destination: CatalogDestination | DiscoveryDestination] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const heading = ref<HTMLElement>()
const settingsHeader = computed(() => ['general-settings', 'storage-settings', 'recommendation-settings', 'ai-settings', 'account', 'import'].includes(props.section) && document.documentElement.hasAttribute('data-ambient-desktop'))
const sourceHeader = computed(() => props.section === 'source-settings' && document.documentElement.hasAttribute('data-ambient-desktop'))
const greeting = ref(homeGreetingKey(new Date()))
let greetingTimer: ReturnType<typeof setInterval> | undefined
onMounted(() => {
  greetingTimer = setInterval(() => { greeting.value = homeGreetingKey(new Date()) }, 30_000)
})
onUnmounted(() => clearInterval(greetingTimer))

const artistProfile = ref<Awaited<ReturnType<typeof readArtistProfile>>>()
const featured = computed(() => props.section === 'catalog' && (Boolean(props.playlist) || ['artist', 'release', 'liked', 'discovery'].includes(props.view.kind)))
const artist = computed(() => !props.playlist && (props.view.kind === 'artist' || (props.view.kind === 'discovery' && props.view.scope === 'artist')))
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
  if (props.section === 'ai-settings') return t('aiAdmin.title')
  return t(props.section === 'account' ? 'settingsAccount' : props.section === 'general-settings' ? 'settingsGeneral' : props.section === 'storage-settings' ? 'settingsStorage' : props.section === 'settings' ? 'settings' : props.section === 'import' ? 'importTitle' : props.section === 'downloads' ? 'downloadsTitle' : props.view.kind === 'search' ? 'catalogResults' : props.view.kind === 'liked' ? 'libraryLikedTracks' : 'home')
})
const label = computed(() => {
  if (!featured.value) return undefined
  if (props.playlist || props.view.kind === 'liked') return t('collectionPlaylist')
  if (artist.value) return t('catalogArtist')
  if (props.view.kind === 'release' || props.view.kind === 'discovery') return t('trackListAlbum')
  return t('library')
})
const subtitle = computed(() => {
  if (props.section !== 'catalog') return undefined
  if (!props.playlist && props.view.kind !== 'liked') return props.collectionSubtitle
  return [props.username, props.collectionSubtitle || (props.playlist ? t('playlistItemCount', { count: props.playlist.item_count }) : undefined)].filter(Boolean).join(' · ')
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
  if (catalogOverride.value?.artwork || catalogOverride.value?.locked) return catalogOverride.value.artwork
  if (view.kind !== 'discovery') return artwork.value
  if (view.scope === 'artist' && isNativeApp() && !view.artworkResolved && !view.artwork?.startsWith('data:image/')) return undefined
  return view.artwork
})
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
const editor = catalogEditorNavigation()
const canCreateAlbum = computed(() => props.editArtwork && props.section === 'library-albums')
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

const artworkEditor = ref<InstanceType<typeof CatalogArtworkEditor>>()
const canEditArtwork = computed(() => Boolean(props.editArtwork && artworkTarget.value))
defineExpose({
  focus: () => heading.value?.focus({ preventScroll: true }),
  canEditArtwork,
  displayedArtwork,
  openArtistEditor: () => { if (artistTarget.value && props.editArtwork) editor?.artist(artistTarget.value) },
  openAlbumEditor: () => { if (props.view.kind === 'release' && props.editArtwork) editor?.album(props.view.id) },
  openArtworkEditor: () => { if (canEditArtwork.value) artworkEditor.value?.show() },
})
const artworkRevision = ref(0)
watch([artworkTarget, artworkRevision, () => props.artworkProfile, () => props.artworkOffline], ([target], _, onCleanup) => {
  catalogOverride.value = undefined
  if (!target || props.view.kind !== 'discovery' || !isNativeApp()) return
  let current = true
  onCleanup(() => { current = false })
  void readArtworkOverride(target, Boolean(props.artworkOffline), true).then((result) => {
    if (current) catalogOverride.value = result
  }).catch(() => { /* retain the usual artwork path if the override cannot be read */ })
}, { immediate: true, flush: 'sync' })
const canonicalArtwork = computed(() => {
  const view = props.view
  return props.section === 'catalog' && !props.playlist && (view.kind === 'release' || view.kind === 'artist')
    ? view : undefined
})
watch([canonicalArtwork, artworkRevision, () => props.artworkProfile, () => props.artworkOffline], ([view], previous, onCleanup) => {
  if (view?.id !== previous?.[0]?.id || view?.kind !== previous?.[0]?.kind || props.artworkProfile !== previous?.[2]) artwork.value = null
  if (!view || !isNativeApp()) return
  let current = true
  onCleanup(() => { current = false })
  void readCatalogArtwork(view.kind, view.id, true, Boolean(props.artworkOffline)).then((value) => {
    if (current) artwork.value = value
  }).catch(() => { /* artwork is optional */ })
}, { immediate: true })
</script>

<template>
  <header v-if="sourceHeader" :class="$style['source-header']" data-source-settings-header>
    <div id="source-breadcrumb" :class="$style.breadcrumb" />
    <h1 id="workspace-heading" ref="heading" tabindex="-1">
      {{ title }}
    </h1>
    <div id="source-scope-tabs" :class="$style['source-scope']" />
  </header>
  <header v-else-if="settingsHeader" :class="[$style['settings-header'], { [$style['import-header']]: section === 'import' }]" data-settings-header>
    <div id="settings-page-back" :class="$style.breadcrumb" />
    <h1 id="workspace-heading" ref="heading" tabindex="-1">
      {{ title }}
    </h1>
    <div v-if="section === 'import'" id="import-source-tabs" :class="$style['import-tabs']" />
    <div v-if="section === 'import'" id="import-history-action" :class="$style['import-history']" />
    <div v-if="section === 'storage-settings'" id="storage-header-action" :class="$style['settings-actions']" />
    <div v-if="section === 'recommendation-settings'" id="recommendation-header-action" :class="$style['settings-actions']" />
  </header>
  <UiCollectionHeader v-else-if="!hideHeading" :featured="featured" :variant="artist && featured ? 'compact' : 'ambient'" :artwork="displayedArtwork" :label="label" :subtitle="albumArtists.length ? undefined : subtitle" :fallback-gradient="!playlist && view.kind === 'liked'">
    <template #fallback>
      <component :is="fallback" :size="48" />
    </template>
    <h1 id="workspace-heading" ref="heading" tabindex="-1">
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
    <UiButton v-if="canCreateArtist" type="button" variant="primary" @click="editor?.artist()">
      <UserRoundPlus :size="19" aria-hidden="true" /> {{ t('artistEditor.create') }}
    </UiButton>
    <UiButton v-if="canCreateAlbum" type="button" variant="primary" @click="editor?.album()">
      <Disc3 :size="19" aria-hidden="true" /> {{ t('albumEditor.create') }}
    </UiButton>
    <UiDisclosure v-if="artistProfile?.biography" compact :label="t('artistEditor.biography')">
      <p :class="$style.description" :lang="artistProfile.language ?? undefined">
        {{ artistProfile.biography }}
      </p>
    </UiDisclosure>
    <template v-if="featured && !artist && (playlist || view.kind === 'liked' || view.kind === 'release' || (view.kind === 'discovery' && view.scope === 'release'))" #collection-actions>
      <div id="collection-header-actions" />
    </template>
    <template v-if="artist && featured" #actions>
      <div id="artist-header-actions" />
    </template>
  </UiCollectionHeader>
  <h1 v-else id="workspace-heading" ref="heading" tabindex="-1" :class="$style['screen-reader']">
    {{ title }}
  </h1>
  <CatalogArtworkEditor
    v-if="canEditArtwork && artworkTarget" ref="artworkEditor"
    :key="`${artworkProfile}:${artworkTarget.kind}:${artworkTarget.id}`"
    :target="artworkTarget" @updated="artworkRevision++"
  />
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.screen-reader {
  position: absolute;
  inline-size: 1px;
  block-size: 1px;
  overflow: hidden;
  clip-path: inset(50%);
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

.source-header {
  display: flex;
  flex: 0 0 auto;
  min-inline-size: 0;
  flex-wrap: wrap;
  align-items: center;
  gap: 16px;
  min-block-size: 58px;
}

.source-header h1 {
  margin: 0;

  @include type.text-style(title);
}

.source-scope {
  margin-inline-start: auto;
}

.breadcrumb {
  display: flex;
  align-items: center;
}


.settings-header {
  display: flex;
  flex: 0 0 auto;
  flex-wrap: wrap;
  align-items: center;
  min-block-size: 78px;
  min-inline-size: 0;
  gap: 12px;
  padding: 18px 34px;
  border-block-end: 1px solid var(--glass-border);
}

.settings-header h1 {
  margin: 0;
  min-inline-size: 0;

  @include type.text-style(title);
  @include type.text-weight(extra-bold);
}

.import-header {
  min-block-size: 58px;
  border: 0;
  padding: 0 4px;
}

.import-tabs, .import-history, .settings-actions {
  display: flex;
  align-items: center;
}

.import-tabs {
  flex: 1;
  justify-content: center;
}

.import-history, .settings-actions {
  margin-inline-start: auto;
}
</style>
