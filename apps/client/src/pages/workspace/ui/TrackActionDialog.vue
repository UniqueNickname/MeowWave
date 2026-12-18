<script setup lang="ts">
import type { PlaybackTrack, TrackDestination, TrackMenuMode, TrackMenuTarget } from '../../../entities/playback-queue'
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { CatalogTrack, DiscoveryTrack, DownloadItem, ExternalTrack } from '../../../shared/platform'
import { ChevronDown, ChevronUp, Disc3, FolderOpen, Link2, ListEnd, ListPlus, ListStart, Radio, ThumbsDown, UserRound, X } from '@lucide/vue'
import { computed, onMounted, onUnmounted, ref } from 'vue'
import { useI18n } from 'vue-i18n'
import { artistDestination, trackAlbumDestination, useTrackMetadata } from '../../../entities/catalog-entry'
import { downloadDiscoveryId, downloadedAlbum, downloadedArtist, useDiscoveryCredits } from '../../../entities/playback-queue'
import { resolveDiscoveryTrack } from '../../../features/discover-music'
import { DownloadFileDetails } from '../../../features/manage-downloads'
import { checkMusicSource, discoverCatalog, publishExternalRecording } from '../../../shared/platform'
import { readPlayerRecording } from '../../../shared/platform/catalog'
import { requestExternalPlaylist } from '../../../shared/platform/music'
import { notify, UiIconButton, UiMediaPicker, UiModal } from '../../../shared/ui'

const props = defineProps<{ target: TrackMenuTarget; mode: TrackMenuMode; playlists: { id: string; title: string; subtitle?: string; artwork?: string | null }[]; catalogPlaylistAvailable: boolean; downloadItems: DownloadItem[]; radioEnabled?: boolean; canManualDownload?: (track: PlaybackTrack) => boolean }>()
const emit = defineEmits<{ close: []; open: [destination: TrackDestination]; queue: [track: PlaybackTrack, next: boolean]; playlist: [track: CatalogTrack | DiscoveryTrack, savedId?: string]; radio: [recordingId: string]; lessLike: [recordingId: string]; manualDownload: [track: PlaybackTrack] }>()
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const modal = ref<InstanceType<typeof UiModal>>()
const ready = ref(false)
const resolved = ref<CatalogTrack>()
const contributors = ref<TrackDestination[]>()
const credits = useDiscoveryCredits()
const discoveryAlbum = ref<TrackDestination>()
const localDownload = computed(() => {
  const requested = props.target.recordingId
  const exactFile = requested && props.downloadItems.find(item => item.recording_id === requested)
  if (exactFile) return exactFile
  const id = resolved.value?.id
  if (id) return props.downloadItems.find(item => item.recording_id === id)
  const value = props.target.track
  if (value?.kind !== 'discovery') return undefined
  const exact = props.downloadItems.filter(item => downloadDiscoveryId(item) === value.track.id)
  return exact.length === 1 ? exact[0] : undefined
})
const expanded = ref(props.mode === 'artists')
const choosing = ref(false)
const playlistId = ref('')
const playlistError = ref<keyof Messages>()
let playlistRetry: { playlist: string; id: string } | undefined
const busy = ref(false)
const metadata = useTrackMetadata(() => resolved.value ?? (props.target.track?.kind === 'catalog' ? props.target.track.recording : undefined))
const track = computed<PlaybackTrack | undefined>(() => {
  if (props.target.track?.kind === 'catalog' && metadata.value) return { ...props.target.track, recording: metadata.value }
  return props.target.track ?? (metadata.value ? { kind: 'catalog', recording: metadata.value } : undefined)
})
const localOnly = computed(() => track.value?.kind === 'catalog' && track.value.localOnly === true)
const canQueue = computed(() => Boolean(track.value && (!localOnly.value || localDownload.value)))
const recordingId = computed(() => resolved.value?.id ?? props.target.recordingId ?? (track.value?.kind === 'catalog' ? track.value.recording.id : undefined))
const artists = computed<TrackDestination[]>(() => {
  if (contributors.value) return contributors.value
  const value = track.value
  if (value?.kind === 'discovery') return credits.known(value.track) ?? [{ kind: 'discovery', scope: 'artist', id: value.track.artist.id, title: value.track.artist.name, artwork: value.track.artist.artwork }]
  const recording = value?.kind === 'catalog' ? value.recording : resolved.value
  if (recording?.artists.length) return recording.artists.map(artistDestination)
  if (recording?.metadata?.discovery_artist_id && recording.metadata.artist_label) {
    return [{ kind: 'discovery', scope: 'artist', id: recording.metadata.discovery_artist_id, title: recording.metadata.artist_label }]
  }
  const artist = downloadedArtist(localDownload.value)
  return artist ? [artist] : []
})
const album = computed<TrackDestination | undefined>(() => {
  const value = track.value
  const savedRelease = localDownload.value && value?.kind === 'catalog' ? value.recording.metadata : undefined
  if (savedRelease?.release_id && savedRelease.album_title) {
    return { kind: 'release', id: savedRelease.release_id, title: savedRelease.album_title }
  }
  if (props.target.album) return props.target.album
  const original = props.target.track
  const originalAlbum = original?.kind === 'catalog' ? trackAlbumDestination(original.recording) : undefined
  if (originalAlbum) return originalAlbum
  if (value?.kind === 'discovery' && value.track.album) {
    const item = value.track.album
    return { kind: 'discovery', scope: 'release', id: item.id, title: item.title, artwork: item.artwork }
  }
  return (value?.kind === 'catalog' ? trackAlbumDestination(value.recording) : undefined)
    ?? discoveryAlbum.value ?? downloadedAlbum(localDownload.value)
})
const label = computed(() => t('trackActions', { title: props.target.title }))
const heading = computed(() => [artists.value.map(artist => artist.title).join(', ') || props.target.artistText || localDownload.value?.artist, props.target.title].filter(Boolean).join(' — '))
let disposed = false

function close() {
  modal.value?.dismiss()
}
function go(destination: TrackDestination) {
  emit('open', destination)
}

async function radio() {
  if (recordingId.value) {
    emit('radio', recordingId.value)
    return
  }
  const entry = track.value
  if (!entry || entry.kind === 'catalog' || busy.value) return
  busy.value = true
  try {
    let source: ExternalTrack | undefined
    if (entry.kind === 'external') source = await checkMusicSource(entry.track) ? entry.track : undefined
    else {
      await resolveDiscoveryTrack(entry.track, async candidate => {
        if (!await checkMusicSource(candidate)) return false
        source = candidate
        return true
      }, () => !disposed)
    }
    if (disposed) return
    if (!source) {
      notify.error(t('recommendationRadioError'))
      return
    }
    const discovery = entry.kind === 'discovery' ? entry.track : undefined
    const artists = discovery
      ? [...new Set([discovery.artist.name, ...(discovery.contributors ?? []).map(artist => artist.name)])].slice(0, 20)
      : source.artists?.length ? source.artists : source.channel ? [source.channel] : []
    const seed = await publishExternalRecording({
      title: discovery?.title ?? source.title,
      artists,
      duration_ms: discovery?.duration_ms ?? source.duration_ms ?? undefined,
      version_kind: 'unknown',
      source: { provider: source.provider, external_key: source.external_id },
    }, crypto.randomUUID())
    if (!disposed) emit('radio', seed.id)
  } catch {
    if (!disposed) notify.error(t('recommendationRadioError'))
  } finally {
    busy.value = false
  }
}
function openArtists() {
  if (artists.value.length === 1) go(artists.value[0]!)
  else expanded.value = !expanded.value
}
async function openAlbum() {
  if (album.value) {
    go(album.value)
    return
  }
  const value = track.value
  if (value?.kind !== 'catalog' || localOnly.value) return
  if (!value.recording.artists.length || !value.recording.duration_ms) {
    notify.error(t('trackAlbumUnavailable'))
    return
  }
  busy.value = true
  try {
    const recording = value.recording
    const query = Array.from([...recording.artists.map(artist => artist.name), recording.title].join(' ')).slice(0, 200).join('')
    const result = await discoverCatalog({ q: query, scope: 'recording' })
    const norm = (text: string) => text.normalize('NFKC').toLowerCase().trim()
    const matches = result.tracks.filter(item => item.album && norm(item.title) === norm(recording.title)
      && recording.artists.some(artist => norm(artist.name) === norm(item.artist.name))
      && recording.duration_ms && Math.abs(recording.duration_ms - item.duration_ms) <= 5000)
    const unique = [...new Map(matches.map(item => [item.album!.id, item.album!])).values()]
    if (!disposed && unique.length === 1) {
      const item = unique[0]!
      go({ kind: 'discovery', scope: 'release', id: item.id, title: item.title, artwork: item.artwork })
    } else if (!disposed) notify.error(t('trackAlbumUnavailable'))
  } catch {
    if (!disposed) notify.error(t('trackAlbumUnavailable'))
  } finally {
    busy.value = false
  }
}
function addToPlaylist() {
  const value = track.value
  if (value?.kind === 'catalog') emit('playlist', value.recording)
  else if (resolved.value) emit('playlist', resolved.value)
  else if (value?.kind === 'discovery') emit('playlist', value.track, localDownload.value?.recording_id)
  else {
    playlistId.value = ''
    playlistError.value = undefined
    choosing.value = true
  }
}
async function submitPlaylist() {
  const value = track.value
  if (value?.kind !== 'external' || !props.playlists.some(item => item.id === playlistId.value) || busy.value) return
  if (playlistRetry?.playlist !== playlistId.value) playlistRetry = { playlist: playlistId.value, id: crypto.randomUUID() }
  const operation = playlistRetry
  busy.value = true
  playlistError.value = undefined
  try {
    await requestExternalPlaylist(value.track, operation.playlist, operation.id)
    if (!disposed) emit('close')
  } catch {
    if (!disposed) playlistError.value = 'playlistAddError'
  } finally {
    busy.value = false
  }
}
onMounted(async () => {
  const value = props.target.track
  if (value?.kind === 'discovery') contributors.value = props.target.artists ?? await credits.load(value.track)
  else if (value?.kind !== 'catalog' && (props.target.recordingId || value?.kind === 'external')) {
    resolved.value = await readPlayerRecording(props.target.recordingId, value?.kind === 'external' ? value.track : undefined).catch(() => null) ?? undefined
  }
  if (disposed) return
  // Downloaded recordings can have a provisional canonical entry without
  // credits or release placement. Resolve the saved provider ID, never a
  // title-only search, to get the same destinations as the discovery row.
  const id = downloadDiscoveryId(localDownload.value)
  if (id && !localOnly.value && value?.kind !== 'discovery') {
    const details = await discoverCatalog({ scope: 'recording', id, offset: 0 }).catch(() => undefined)
    if (disposed) return
    const exact = details?.tracks.find(item => item.id === id)
    if (exact) {
      contributors.value = [...new Map([exact.artist, ...(details?.artists ?? [])].map(artist => [artist.id, {
        kind: 'discovery' as const, scope: 'artist' as const, id: artist.id, title: artist.name, artwork: artist.artwork,
      }])).values()]
      if (exact.album) discoveryAlbum.value = { kind: 'discovery', scope: 'release', id: exact.album.id, title: exact.album.title, artwork: exact.album.artwork }
    }
  }
  if (props.mode === 'artists' && artists.value.length === 1) {
    go(artists.value[0]!)
    return
  }
  ready.value = true

})
onUnmounted(() => {
  disposed = true

})
</script>

<template>
  <UiModal ref="modal" :open="ready" :dismissible="!busy" size="wide" flush :aria-label="label" @close="$emit('close')">
    <header :class="$style.header">
      <strong :title="heading">{{ heading }}</strong>
      <UiIconButton compact :label="t('close')" :disabled="busy" @click="close">
        <X :size="20" aria-hidden="true" />
      </UiIconButton>
    </header>
    <div v-if="choosing" :class="$style.picker">
      <UiMediaPicker
        v-model="playlistId" :title="t('playlistAddTrack', { title: target.title })" :items="playlists"
        :submit-label="t('playlistAdd')" :cancel-label="t('playlistCancel')" :empty-label="t('playlistPickerEmpty')"
        :busy="busy" :error="playlistError ? t(playlistError) : undefined"
        @submit="submitPlaylist" @cancel="choosing = false"
      />
    </div>
    <div v-else :class="$style.menu" role="menu" :aria-label="label">
      <template v-if="mode === 'actions'">
        <button v-for="action in target.queueActions ?? []" :key="action.kind" type="button" role="menuitem" :aria-label="action.label" :disabled="busy || action.disabled" @click="action.run(); close()">
          <component :is="{ open: FolderOpen, up: ChevronUp, down: ChevronDown, remove: X }[action.kind]" :size="20" aria-hidden="true" /> {{ action.label }}
        </button>
        <button v-if="!localOnly && radioEnabled && (recordingId || track)" type="button" role="menuitem" :disabled="busy" @click="radio">
          <Radio :size="20" aria-hidden="true" /> {{ t('recommendationStartRadio') }}
        </button>
        <button v-if="!localOnly && radioEnabled && recordingId" type="button" role="menuitem" :disabled="busy" @click="$emit('lessLike', recordingId)">
          <ThumbsDown :size="20" aria-hidden="true" /> {{ t('recommendationLessLike') }}
        </button>
        <button v-if="track && canQueue" type="button" role="menuitem" :aria-label="t('trackPlayNext')" :disabled="busy" @click="$emit('queue', track, true)">
          <ListStart :size="20" aria-hidden="true" /> {{ t('trackPlayNext') }}
        </button>
        <button v-if="track && canQueue" type="button" role="menuitem" :aria-label="t('queueAddTrack', { title: target.title })" :disabled="busy" @click="$emit('queue', track, false)">
          <ListEnd :size="20" aria-hidden="true" /> {{ t('trackAddQueue') }}
        </button>
        <button v-if="track && playlists.length && (track.kind === 'external' && !resolved || catalogPlaylistAvailable)" type="button" role="menuitem" :aria-label="t('playlistAddTrack', { title: target.title })" :disabled="busy" @click="addToPlaylist">
          <ListPlus :size="20" aria-hidden="true" /> {{ t('trackAddPlaylist') }}
        </button>
        <button v-if="!localOnly && track && canManualDownload?.(track)" type="button" role="menuitem" :disabled="busy" @click="$emit('manualDownload', track)">
          <Link2 :size="20" aria-hidden="true" /> {{ t('downloadManualSource') }}
        </button>
        <button v-if="album || (!localOnly && track?.kind === 'catalog')" type="button" role="menuitem" :disabled="busy" @click="openAlbum">
          <Disc3 :size="20" aria-hidden="true" /> {{ t('trackGoAlbum') }}
        </button>
        <button v-if="artists.length" type="button" role="menuitem" :aria-expanded="artists.length > 1 ? expanded : undefined" :disabled="busy" @click="openArtists">
          <UserRound :size="20" aria-hidden="true" /> {{ t(artists.length > 1 ? 'trackGoArtists' : 'trackGoArtist') }}
          <component :is="expanded ? ChevronUp : ChevronDown" v-if="artists.length > 1" :class="$style.chevron" :size="16" aria-hidden="true" />
        </button>
      </template>
      <template v-if="expanded">
        <button v-for="artist in artists" :key="artist.id" type="button" role="menuitem" :class="$style.artist" @click="go(artist)">
          <UserRound :size="18" aria-hidden="true" /> {{ artist.title }}
        </button>
        <p v-if="!artists.length">
          {{ t('trackArtistUnavailable') }}
        </p>
      </template>
    </div>
    <div v-if="!choosing && mode === 'actions' && localDownload" :class="$style.file">
      <DownloadFileDetails :item="localDownload" />
    </div>
  </UiModal>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.header {
  display: flex;
  align-items: center;
  gap: var(--space-sm);
  padding: var(--space-sm) var(--space-md);
  border-block-end: 1px solid var(--color-panel-border);
}

.file {
  padding: var(--space-sm) var(--space-md) var(--space-md);
}

.header strong {
  flex: 1;
  min-inline-size: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.menu {
  display: grid;
  padding: var(--space-sm);
}

.menu button {
  display: flex;
  align-items: center;
  gap: var(--space-md);
  min-block-size: 3rem;
  padding: var(--space-sm);
  border: 0;
  border-radius: var(--radius-control);
  background: transparent;
  color: inherit;

  @include type.text-inherit;
  @include type.text-align-start;

  cursor: pointer;
}

.menu button:hover:enabled, .menu button:focus-visible {
  background: var(--color-hover);
}

.menu button:disabled {
  opacity: 0.5;
  cursor: default;
}

.menu svg {
  flex: none;
  color: var(--color-text-secondary);
}

.menu .artist {
  padding-inline-start: 2rem;
}

.chevron {
  margin-inline-start: auto;
}

.picker {
  padding: var(--space-md);
}
</style>
