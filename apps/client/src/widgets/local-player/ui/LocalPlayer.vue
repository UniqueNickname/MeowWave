<script setup lang="ts">
import type { ContextItem, PlaybackTrack, QueueItem } from '../../../entities/playback-queue'
import type { LyricsQuery } from '../../../features/lyrics'
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { AudioAction, AudioSnapshot, CatalogTrack, DownloadItem, DownloadStatus } from '../../../shared/platform'
import { Download, FolderOpen, Heart, ListMusic, Music2, Volume2 } from '@lucide/vue'
import { computed, onMounted, onUnmounted, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { usePlaybackContext } from '../../../entities/playback-queue'
import { LyricsPanel } from '../../../features/lyrics'
import { cancelDownload, controlAudio, getNativeRuntime, openAudioFile, openCatalogSource, openExternalAudio, openManagedAudio, readDownloadStatus, startDownload } from '../../../shared/platform'
import { UiButton, UiIconButton, UiPanel, UiPlayerBar } from '../../../shared/ui'
import { openDiscoveryAudio } from '../model/openDiscoveryAudio'
import { pendingTrack } from '../model/pendingTrack'
import { exhaustedSources, message } from '../model/playbackErrors'
import { usePlayerArtwork } from '../model/usePlayerArtwork'
import PlayerTransport from './PlayerTransport.vue'

const props = defineProps<{ queueOpen: boolean; queueItems: QueueItem[]; likeState: (track: CatalogTrack) => CatalogTrack['like']; likeSaving: boolean; likeError?: keyof Messages }>()
const emit = defineEmits<{ available: [value: boolean]; alternatives: [recording: CatalogTrack]; toggleQueue: []; toggleLike: [recording: CatalogTrack] }>()
const playback = usePlaybackContext(() => props.queueItems)
const { context: contextItems, sequence } = playback
const { currentId: activeQueueId, shuffle, repeat, nextItem, previousItem } = sequence
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const supported = ref(false)
const snapshot = ref<AudioSnapshot>()
const busy = ref(false)
const error = ref<keyof Messages>()
const seekPreview = ref<number>()
const activeRecording = ref<CatalogTrack>()
const activeRecordingId = computed(() => activeRecording.value?.id)
const activeArtist = ref('')
const currentLike = computed(() => activeRecording.value ? props.likeState(activeRecording.value) : undefined)
const { artwork, external: setExternalArtwork } = usePlayerArtwork(() => activeRecording.value)
const sourceRecording = ref<CatalogTrack>()
const downloading = ref(false)
const downloadError = ref<keyof Messages>()
const downloadStatus = ref<DownloadStatus | null>(null)
let downloadTimer: ReturnType<typeof setInterval> | undefined
const lyricsOpen = ref(false)
const lyricsOffset = ref(0)
const lyricsQuery = computed<LyricsQuery | undefined>(() => {
  const recording = activeRecording.value
  if (!recording || !snapshot.value?.title || !recording.artists.length) return undefined
  return {
    recording_id: recording.id,
    title: recording.title,
    artist: recording.artists.map(artist => artist.name).join(', '),
    duration_ms: recording.duration_ms ?? snapshot.value.duration_ms ?? undefined,
    version_kind: recording.version_kind,
  }
})
const lyricsPosition = computed(() => ({
  position_ms: snapshot.value?.position_ms ?? 0,
  duration_ms: snapshot.value?.duration_ms ?? undefined,
  user_offset_ms: lyricsOffset.value,
  can_seek: !busy.value && snapshot.value?.can_seek === true,
}))
let generation = 0
let polling = false
let disposed = false
let timer: ReturnType<typeof setInterval> | undefined

async function update(run: () => Promise<AudioSnapshot | null>, opened?: (next: AudioSnapshot) => void) {
  if (busy.value) return false
  const request = ++generation
  busy.value = true
  error.value = undefined
  try {
    const next = await run()
    if (request === generation && next) {
      snapshot.value = next
      opened?.(next)
      return Boolean(next.title && !next.error && next.state !== 'error')
    }
    return false
  } catch (reason) {
    if (request === generation) error.value = message(reason)
    if (reason === 'AUDIO_LINK_STORAGE_UNAVAILABLE') {
      // The file may have opened before saving its association failed.
      const current = await controlAudio({ kind: 'snapshot' }).catch(() => undefined)
      if (request === generation && current) {
        snapshot.value = current
        openedTrack()
        return Boolean(current.title && !current.error && current.state !== 'error')
      }
    }
    return false
  } finally {
    if (request === generation) busy.value = false
  }
}

async function poll() {
  if (busy.value || polling || !snapshot.value?.title || snapshot.value.state === 'error') return
  const request = generation
  polling = true
  try {
    const next = await controlAudio({ kind: 'snapshot' })
    if (request === generation) snapshot.value = next
  } catch (reason) {
    if (request === generation) error.value = message(reason)
  } finally {
    polling = false
  }
}

function apply(action: AudioAction) {
  return update(() => controlAudio(action))
}

function openedTrack(recording?: CatalogTrack, queueId?: string) {
  sequence.select(queueId)
  activeRecording.value = recording
  if (!recording) setExternalArtwork()
  activeArtist.value = recording?.artists.map(artist => artist.name).join(', ') ?? ''
  lyricsOffset.value = 0
}

function openRecording(recording: CatalogTrack, queueId?: string) {
  if (busy.value) return
  playback.leave(queueId)
  return update(() => openAudioFile(recording.id), next => openedTrack(next.title && !next.error ? recording : undefined, next.title && !next.error ? queueId : undefined))
}

function selectSource(recording: CatalogTrack) {
  if (busy.value || downloading.value) return
  sourceRecording.value = recording
  downloadError.value = undefined
}

async function playContextItem(item: ContextItem) {
  if (busy.value || disposed) return false
  const entry = item.track
  const pending = pendingTrack(entry, snapshot.value?.volume ?? 1)
  const success = await update(async () => {
    // Change the visible selection before any asynchronous work. Stop the
    // native engine before resolving or opening another audio source.
    openedTrack(entry.kind === 'catalog' ? entry.recording : undefined, item.id)
    if (entry.kind === 'discovery') {
      activeArtist.value = entry.track.artist.name
      setExternalArtwork(entry.artwork ?? entry.track.album?.artwork ?? undefined)
    } else if (entry.kind === 'external') {
      activeArtist.value = entry.track.channel ?? ''
    }
    seekPreview.value = undefined
    snapshot.value = pending
    await controlAudio({ kind: 'stop' })
    if (disposed) return null
    if (entry.kind === 'catalog') return openCatalogSource(entry.recording.id)
    if (entry.kind === 'external') return openExternalAudio(entry.track)
    return openDiscoveryAudio(entry.track, () => !disposed)
  })
  if (!disposed) {
    if (!success) {
      // Keep the selected metadata and do not poll a stopped engine into
      // replacing it with the previous title or an empty snapshot.
      snapshot.value = { ...pending, state: 'error' }
      error.value ??= 'musicPlaybackUnavailable'
    } else if (entry.kind === 'catalog' && !downloading.value && sourceRecording.value?.id === entry.recording.id) {
      sourceRecording.value = undefined
    }
  }
  return success
}

function playContext(tracks: PlaybackTrack[], index: number) {
  if (busy.value) return
  const item = playback.begin(tracks, index)
  if (item) return playContextItem(item)
}

function playQueueItem(id: string) {
  if (busy.value) return
  playback.leave(id)
  const item = playback.items.value.find(item => item.id === id)
  if (item) return playContextItem(item)
}

function nextTrack() {
  if (nextItem.value) void playContextItem(nextItem.value)
}

function previousTrack() {
  if (snapshot.value?.can_seek && snapshot.value.position_ms > 3000) void apply({ kind: 'seek', position_ms: 0 })
  else if (previousItem.value) void playContextItem(previousItem.value)
}

watch(() => snapshot.value?.state, (state, previous) => {
  if (state !== 'ended' || previous === 'ended' || busy.value) return
  if (repeat.value === 'one') void apply({ kind: 'play' })
  else nextTrack()
})

async function playSource() {
  const recording = sourceRecording.value
  if (!recording || busy.value || downloading.value) return
  await playContext([{ kind: 'catalog', recording }], 0)
}

function downloadRecording(recording: CatalogTrack) {
  if (busy.value || downloading.value) return
  selectSource(recording)
  void downloadSource()
}

function openManagedTrack(item: DownloadItem) {
  if (busy.value) return
  playback.leave()
  return update(() => openManagedAudio(item.recording_id), () => openedTrack())
}

async function pollDownload() {
  try {
    const next = await readDownloadStatus()
    if (!disposed) downloadStatus.value = next
  } catch {
    // The start command reports the final error; polling is informational.
  }
}

async function downloadSource() {
  const recording = sourceRecording.value
  if (!recording || downloading.value) return
  downloading.value = true
  downloadError.value = undefined
  downloadStatus.value = null
  downloadTimer = setInterval(pollDownload, 500)
  try {
    await startDownload(recording.id)
    if (!disposed) {
      await pollDownload()
    }
  } catch (reason) {
    if (!disposed) {
      if (exhaustedSources(reason)) emit('alternatives', recording)
      downloadError.value = reason === 'DOWNLOAD_IDENTITY_MISMATCH' ? 'downloadMismatch'
        : reason === 'DOWNLOAD_BUSY' ? 'downloadBusy'
          : reason === 'DOWNLOAD_CANCELED' ? 'downloadCanceled'
            : message(reason)
    }
  } finally {
    clearInterval(downloadTimer)
    if (!disposed) downloading.value = false
  }
}

async function cancelSourceDownload() {
  const recording = sourceRecording.value
  if (!recording) return
  try {
    await cancelDownload(recording.id)
    await pollDownload()
  } catch {
    if (!disposed) downloadError.value = 'downloadCancelFailed'
  }
}

function openLocalFile() {
  if (busy.value) return
  playback.leave()
  return update(openAudioFile, () => openedTrack())
}

function seekLyrics(position_ms: number) {
  if (snapshot.value?.can_seek) void apply({ kind: 'seek', position_ms })
}

defineExpose({ openRecording, openManagedTrack, selectSource, playContext, playContextItem, playQueueItem, downloadRecording, busy, downloading, activeRecordingId, activeQueueId, contextItems })

function changePosition(event: Event) {
  const control = event.target as HTMLInputElement
  void apply({ kind: 'seek', position_ms: control.valueAsNumber }).finally(() => { seekPreview.value = undefined })
}

function previewPosition(event: Event) {
  seekPreview.value = (event.target as HTMLInputElement).valueAsNumber
}

function changeVolume(event: Event) {
  const control = event.target as HTMLInputElement
  void apply({ kind: 'volume', value: control.valueAsNumber / 100 })
}

function time(milliseconds: number) {
  const seconds = Math.floor(milliseconds / 1000)
  return `${Math.floor(seconds / 60)}:${String(seconds % 60).padStart(2, '0')}`
}

onMounted(async () => {
  try {
    const runtime = await getNativeRuntime()
    if (disposed || runtime?.platform !== 'windows') return
    supported.value = true
    emit('available', true)
    timer = setInterval(poll, 400)
  } catch {
    // The local player is optional when no native runtime is available.
  }
})

onUnmounted(() => {
  disposed = true
  generation++
  clearInterval(timer)
  clearInterval(downloadTimer)
  emit('available', false)
  if (supported.value) void controlAudio({ kind: 'stop' }).catch(() => undefined)
})
</script>

<template>
  <footer v-if="supported" id="local-player" :class="$style['local-player']" :aria-label="t('audioPlayer')">
    <UiPlayerBar>
      <template #track>
        <span :class="$style.artwork" aria-hidden="true">
          <img v-if="artwork" :src="artwork" alt="" @error="artwork = null">
          <Music2 v-else :size="20" />
        </span>
        <div :class="$style.track">
          <strong :title="snapshot?.title ?? t('audioPlayer')">{{ snapshot?.title ?? t('audioPlayer') }}</strong>
          <span v-if="activeArtist" :title="activeArtist">{{ activeArtist }}</span>
        </div>
        <UiIconButton
          v-if="activeRecording && currentLike" id="player-like" compact :label="t('trackLike', { title: activeRecording.title })"
          :pressed="currentLike.active" :disabled="likeSaving || currentLike.conflict" :class="$style.like"
          @click="$emit('toggleLike', activeRecording)"
        >
          <Heart :size="19" aria-hidden="true" />
        </UiIconButton>
      </template>
      <template #transport>
        <PlayerTransport
          :playing="snapshot?.state === 'playing'" :busy="busy" :can-play="Boolean(snapshot?.title && snapshot.state !== 'error')"
          :can-next="Boolean(nextItem)" :can-previous="Boolean(previousItem || (snapshot?.can_seek && snapshot.position_ms > 3000))"
          :shuffle="shuffle" :repeat="repeat" @toggle-play="apply({ kind: snapshot?.state === 'playing' ? 'pause' : 'play' })"
          @previous="previousTrack" @next="nextTrack" @toggle-shuffle="sequence.toggleShuffle" @cycle-repeat="sequence.cycleRepeat"
        />
      </template>
      <template #progress>
        <span :class="$style.time">{{ time(seekPreview ?? snapshot?.position_ms ?? 0) }}</span>
        <input
          id="audio-position" :class="$style.position" type="range" min="0" :max="snapshot?.duration_ms ?? 0"
          :value="seekPreview ?? snapshot?.position_ms ?? 0" :disabled="busy || !snapshot?.can_seek" :aria-label="t('audioPosition')"
          @input="previewPosition" @change="changePosition" @pointercancel="seekPreview = undefined"
        >
        <span :class="$style.time">{{ snapshot?.duration_ms == null ? '—' : time(snapshot.duration_ms) }}</span>
      </template>
      <template #actions>
        <UiIconButton v-if="activeRecording" :label="t('trackDownload', { title: activeRecording.title })" :disabled="busy || downloading" @click="downloadRecording(activeRecording)">
          <Download :size="19" aria-hidden="true" />
        </UiIconButton>
        <UiButton v-if="lyricsQuery" id="toggle-lyrics" variant="ghost" :aria-expanded="lyricsOpen" aria-controls="lyrics-panel" @click="lyricsOpen = !lyricsOpen">
          {{ t('lyricsPanel') }}
        </UiButton>
        <UiIconButton id="audio-open" :label="t('audioOpen')" :disabled="busy" @click="openLocalFile">
          <FolderOpen :size="19" aria-hidden="true" />
        </UiIconButton>
        <UiIconButton id="toggle-playback-panel" :label="t('playbackPanel')" :pressed="queueOpen" :aria-expanded="queueOpen" aria-controls="playback-panel" @click="$emit('toggleQueue')">
          <ListMusic :size="20" aria-hidden="true" />
        </UiIconButton>
        <div v-if="snapshot?.title" :class="$style.volume">
          <Volume2 :size="17" aria-hidden="true" />
          <input
            type="range" min="0" max="100" :value="Math.round(snapshot.volume * 100)" :disabled="busy"
            :aria-label="t('audioVolume')" @change="changeVolume"
          >
        </div>
      </template>
      <template v-if="error || snapshot?.error || likeError || snapshot?.state === 'loading'" #feedback>
        <p v-if="error || snapshot?.error || likeError" :class="$style.error" role="alert">
          {{ t(error ?? likeError ?? message(snapshot?.error)) }}
        </p>
        <p v-else :class="$style.status" role="status">{{ t('audioLoading') }}</p>
      </template>
    </UiPlayerBar>
    <UiPanel v-if="sourceRecording" id="catalog-source-playback">
      <strong>{{ sourceRecording.title }}</strong>
      <UiButton id="play-catalog-source" :disabled="busy || downloading" @click="playSource">
        {{ t('musicPlaySaved') }}
      </UiButton>
      <UiButton id="download-catalog-source" :disabled="downloading" @click="downloadSource">
        {{ t('downloadSave') }}
      </UiButton>
      <UiButton v-if="downloading" id="cancel-source-download" variant="ghost" @click="cancelSourceDownload">
        {{ t('downloadCancel') }}
      </UiButton>
      <UiButton variant="ghost" :disabled="busy || downloading" @click="sourceRecording = undefined">
        {{ t('playlistCancel') }}
      </UiButton>
      <p v-if="downloadError" role="alert">
        {{ t(downloadError) }}
      </p>
      <p v-else-if="downloadStatus?.recording_id === sourceRecording.id" role="status">
        {{ t(`download_${downloadStatus.phase}`) }} · {{ t('downloadBytes', { size: (downloadStatus.bytes / (1024 * 1024)).toFixed(1) }) }}
      </p>
      <p v-else-if="downloading" role="status">
        {{ t('download_resolving') }}
      </p>
    </UiPanel>
    <UiPanel v-if="lyricsOpen && lyricsQuery">
      <LyricsPanel :query="lyricsQuery" :position="lyricsPosition" @seek="seekLyrics" @offset="lyricsOffset = $event" />
    </UiPanel>
  </footer>
</template>

<style module lang="scss">
@use '../../../shared/styles/typography' as type;

.local-player {
  grid-column: 1 / -1;
  min-inline-size: 0;
  max-block-size: 40dvh;
  overflow-y: auto;
}

.artwork {
  display: grid;
  flex: none;
  place-items: center;
  inline-size: 3rem;
  block-size: 3rem;
  overflow: hidden;
  border-radius: var(--radius-control);
  background: var(--color-field);
  color: var(--color-accent);
}

.artwork img {
  inline-size: 100%;
  block-size: 100%;
  object-fit: cover;
}

.track {
  display: grid;
  min-inline-size: 0;
}

.track strong, .track span {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.like[aria-pressed='true'] svg {
  fill: currentcolor;
}

.track span, .time {
  @include type.text-style(secondary);

  color: var(--color-text-secondary);
}

.time {
  font-variant-numeric: tabular-nums;
}

.volume {
  display: flex;
  align-items: center;
  gap: var(--space-xs);
}

:where(.local-player) input {
  accent-color: var(--color-accent);
  min-inline-size: 0;
}

.position {
  flex: 1;
}

.volume input {
  inline-size: 4.5rem;
}

.error, .status {
  margin: 0;
}

.error {
  color: var(--color-error);
}

.status {
  color: var(--color-text-secondary);
}
</style>
