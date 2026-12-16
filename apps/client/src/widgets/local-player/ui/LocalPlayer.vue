<script setup lang="ts">
import type { ContextItem, PlaybackTrack, QueueItem, TrackMenuTarget } from '../../../entities/playback-queue'
import type { AppLocale, Messages } from '../../../shared/i18n'
import type { AudioAction, AudioSnapshot, CatalogTrack, CollectionListeningContext, DownloadItem } from '../../../shared/platform'
import type { PlaybackPhase } from '../model/openPlaybackAudio'
import { Heart, ListMusic, MicVocal, Music2, Volume2 } from '@lucide/vue'
import { computed, onMounted, onUnmounted, ref, watch } from 'vue'
import { useI18n } from 'vue-i18n'
import { downloadDiscoveryId, playbackTrackKey, TrackMenuButton, trackMenuTarget, useDiscoveryCredits, usePlaybackContext, useRecentPlayback, useTrackMenu } from '../../../entities/playback-queue'
import { useAlbumDownloadQueue } from '../../../features/discover-music'
import { useLyricsWorkspace } from '../../../features/lyrics'
import { RemoveDownloadDialog, TrackDownloadButton } from '../../../features/manage-downloads'
import { useRadioPlayback } from '../../../features/recommendations'
import { controlAudio, getNativeRuntime, openAudioFile, openManagedAudio } from '../../../shared/platform'
import { readCatalogArtwork } from '../../../shared/platform/catalog'
import { beginForegroundPlayback } from '../../../shared/platform/playbackPriority'
import { notify, UiIconButton } from '../../../shared/ui'
import { buildLyricsQuery } from '../model/buildLyricsQuery'
import { formatPlaybackTime } from '../model/formatPlaybackTime'
import { createPlaybackStop, openPlaybackAudio } from '../model/openPlaybackAudio'
import { pendingTrack } from '../model/pendingTrack'
import { message } from '../model/playbackErrors'
import { useDownloadInventory } from '../model/useDownloadInventory'
import { useLyricsBackfill } from '../model/useLyricsBackfill'
import { usePlayerArtwork } from '../model/usePlayerArtwork'
import { usePlayerDownloadRemoval } from '../model/usePlayerDownloadRemoval'
import { usePlayerTrackActions } from '../model/usePlayerTrackActions'
import { useQueueSourcePrefetch } from '../model/useQueueSourcePrefetch'
import PlayerPresentation from './PlayerPresentation.vue'
import PlayerTransport from './PlayerTransport.vue'

const props = defineProps<{ profile: string; panel: 'queue' | 'lyrics' | null; queueItems: QueueItem[]; likeState: (track: CatalogTrack) => CatalogTrack['like']; likeSaving: boolean; libraryRevision?: number; likeError?: keyof Messages }>()
const emit = defineEmits<{ available: [value: boolean]; togglePanel: [panel: 'queue' | 'lyrics']; toggleLike: [recording: CatalogTrack] }>()
const playback = usePlaybackContext(() => props.queueItems)
const { context: contextItems, sequence } = playback
const { currentId: activeQueueId, shuffle, repeat, nextItem, previousItem } = sequence
const { t } = useI18n<{ message: Messages }, AppLocale>({ useScope: 'global' })
const supported = ref(false)
const expanded = ref(false)
const snapshot = ref<AudioSnapshot>()
const busy = ref(false)
const phase = ref<PlaybackPhase>()
const error = ref<keyof Messages>()
const playbackError = computed(() => error.value ?? (snapshot.value?.error ? message(snapshot.value.error) : snapshot.value?.state === 'error' ? 'audioPlaybackFailed' : undefined))
const playbackStatus = computed<keyof Messages | undefined>(() => phase.value === 'searching' ? 'audioSearching'
  : phase.value ? 'audioPreparing' : snapshot.value?.state === 'loading' ? 'audioBuffering' : playbackError.value)
// Polling can repeat the same failure. Notify only when the error changes.
watch(playbackError, (key) => {
  if (key) notify.error(t(key))
})
watch(() => props.likeError, (key) => {
  if (key) notify.error(t(key))
})
const seekPreview = ref<number>()
const activeRecording = ref<CatalogTrack>()
const activeTrackKey = ref<string>()
const playing = computed(() => snapshot.value?.state === 'playing')
const activeRecordingId = computed(() => activeTrackKey.value?.startsWith('catalog:') ? activeTrackKey.value.slice(8) : undefined)
const activeArtist = ref('')
const inventory = useDownloadInventory()
const { downloadedIds, downloadItems, queuedDownloads, manualId, pendingIds, downloading } = inventory
const { takePreparedSource } = useQueueSourcePrefetch(playback, () => ({
  profile: props.profile, downloaded: downloadedIds.value, downloads: downloadItems.value,
  generation: supported.value && !phase.value && snapshot.value?.title && !snapshot.value.error
    && snapshot.value.state === 'playing' ? snapshot.value.generation : undefined,
}))
const actions = usePlayerTrackActions(inventory, () => activeRecording.value, () => activeTrackKey.value, () => props.libraryRevision ?? 0)
const currentRecording = actions.recording
const albumDownloads = useAlbumDownloadQueue()
watch(() => albumDownloads?.activeCatalogId.value, id => { manualId.value = id }, { flush: 'sync' })
const queuedCurrent = computed(() => currentRecording.value && albumDownloads?.pending({ kind: 'catalog', track: currentRecording.value })
  || actions.entry.value?.kind === 'discovery' && albumDownloads?.pending({ kind: 'discovery', track: actions.entry.value.track }))
const recent = useRecentPlayback(() => props.profile)
const recentTracks = recent.items
watch([playing, activeTrackKey, actions.id, phase], ([isPlaying, key, id, preparing]) => {
  if (!isPlaying || !key || preparing) return
  const saved = actions.saved.value
  const entry: PlaybackTrack | undefined = actions.entry.value ?? (currentRecording.value ? { kind: 'catalog', recording: currentRecording.value } : saved ? {
    kind: 'catalog', recording: { id: saved.recording_id, title: saved.title, duration_ms: saved.duration_ms, version_kind: 'unknown', artists: [] },
    album: saved.album ?? undefined,
  } : undefined)
  const source = actions.source.value
  if (entry) recent.remember(entry, [key, ...(id ? [`catalog:${id}`] : []), ...(source ? [`external:${source.provider}:${source.external_id}`] : [])])
})
const { artwork, external: setExternalArtwork } = usePlayerArtwork(() => currentRecording.value)
const openTrackMenu = useTrackMenu()
const credits = useDiscoveryCredits()
const contributors = ref<Awaited<ReturnType<typeof credits.load>>>()
watch(() => actions.entry.value, async (entry, _, onCleanup) => {
  contributors.value = undefined
  if (entry?.kind !== 'discovery') return
  let current = true
  onCleanup(() => { current = false })
  const artists = await credits.load(entry.track)
  if (current) contributors.value = artists
})
const artistLabel = computed(() => contributors.value?.length ? contributors.value.map(artist => artist.title).join(', ') : currentRecording.value?.artists.length && actions.entry.value?.kind !== 'discovery'
  ? currentRecording.value.artists.map(artist => artist.name).join(', ') : currentRecording.value?.metadata?.artist_label || activeArtist.value || actions.saved.value?.artist || '')
const currentMenuTarget = computed<TrackMenuTarget | undefined>(() => {
  const title = snapshot.value?.title
  if (!title) return undefined
  const entry = actions.entry.value
  const track = entry?.kind === 'catalog' && currentRecording.value ? { ...entry, recording: currentRecording.value }
    : entry ?? (currentRecording.value ? { kind: 'catalog' as const, recording: currentRecording.value } : undefined)
  return track ? { ...trackMenuTarget(track), recordingId: currentRecording.value?.id ?? actions.id.value, artistText: artistLabel.value, artists: contributors.value }
    : { title, recordingId: actions.id.value, artistText: artistLabel.value }
})
function enqueueTrack(track: PlaybackTrack, next: boolean) {
  const current = currentMenuTarget.value?.track
  if (!sequence.currentId.value && current) {
    playback.begin([current], 0)
  }
  playback.enqueue(track, next)
}
const currentLike = computed(() => currentRecording.value ? props.likeState(currentRecording.value) : undefined)
const canLike = computed(() => Boolean(currentLike.value || actions.source.value))
const canDownload = computed(() => Boolean(actions.id.value || actions.source.value))
const liked = computed(() => Boolean(currentLike.value?.active || actions.likedPending.value))
let disposed = false
const { removing, removalTarget, requestRemove, confirmRemove } = usePlayerDownloadRemoval(
  inventory, busy, () => !disposed, title => notify.success(t('downloadRemoved', { title })), key => notify.error(t(key)),
)
const radio = useRadioPlayback(playback, playContextItem, () => notify.error(t('recommendationRadioError')))
const lyricsQuery = computed(() => !phase.value && snapshot.value?.title && !snapshot.value.error ? buildLyricsQuery(snapshot.value, currentRecording.value, actions.entry.value, actions.saved.value) : undefined)
const lyricsPosition = computed(() => ({
  position_ms: snapshot.value?.position_ms ?? 0,
  duration_ms: snapshot.value?.duration_ms ?? undefined,
  user_offset_ms: 0,
  can_seek: !busy.value && snapshot.value?.can_seek === true,
}))
const lyricsWorkspace = useLyricsWorkspace(lyricsQuery, lyricsPosition)
const { text: lyricsText, loading: lyricsLoading, error: lyricsError } = lyricsWorkspace
useLyricsBackfill(downloadItems, lyricsLoading, () => props.profile)
watch([lyricsText, lyricsLoading, lyricsError, () => props.panel, phase], ([text, loading, error, panel, preparing]) => {
  if (panel === 'lyrics' && !preparing && !loading && !text?.lines.length && !error) emit('togglePanel', 'lyrics')
})
let generation = 0
let polling = false
let timer: ReturnType<typeof setInterval> | undefined
const stopPlayback = createPlaybackStop()

async function update(run: (nativeGeneration?: number) => Promise<AudioSnapshot | null>, opened?: (next: AudioSnapshot) => void) {
  if (busy.value) return false
  const request = ++generation
  busy.value = true
  error.value = undefined
  const switching = Boolean(phase.value)
  phase.value = undefined
  try {
    const stopped = switching ? await stopPlayback() : undefined
    if (request !== generation) return false
    const next = await run(stopped?.generation)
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
  if (busy.value || phase.value || polling || !snapshot.value?.title || snapshot.value.state === 'error') return
  const request = generation
  polling = true
  try {
    const next = await controlAudio({ kind: 'snapshot' })
    if (request === generation) {
      snapshot.value = next
      if (!document.querySelector('dialog[data-modal-blocking="true"][open]')) {
        if (next.media_command === 'next') nextTrack()
        else if (next.media_command === 'previous') previousTrack()
      }
    }
  } catch (reason) {
    if (request === generation) error.value = message(reason)
  } finally {
    polling = false
  }
}

function apply(action: AudioAction) {
  if (phase.value) return Promise.resolve(false)
  return update(() => controlAudio(action))
}

function openedTrack(recording?: CatalogTrack, queueId?: string) {
  sequence.select(queueId)
  actions.clear()
  activeRecording.value = recording
  activeTrackKey.value = recording ? playbackTrackKey({ kind: 'catalog', recording }) : undefined
  if (!recording) setExternalArtwork()
  activeArtist.value = recording?.artists.map(artist => artist.name).join(', ') ?? ''
}

function openRecording(recording: CatalogTrack, queueId?: string) {
  if (busy.value) return
  playback.leave(queueId)
  return update(() => openAudioFile(recording.id), next => openedTrack(next.title && !next.error ? recording : undefined, next.title && !next.error ? queueId : undefined))
}

async function playContextItem(item: ContextItem) {
  if (busy.value || disposed) return false
  const request = ++generation
  const current = () => !disposed && request === generation
  const entry = item.track
  const pending = pendingTrack(entry, snapshot.value?.volume ?? 1)
  openedTrack(entry.kind === 'catalog' ? entry.recording : undefined, item.id)
  activeTrackKey.value = playbackTrackKey(entry)
  actions.select(entry)
  if (entry.kind === 'discovery') {
    activeArtist.value = entry.track.artist.name
    setExternalArtwork(entry.artwork ?? entry.track.album?.artwork ?? undefined)
  } else if (entry.kind === 'external') {
    activeArtist.value = entry.track.channel ?? ''
  }
  seekPreview.value = undefined
  error.value = undefined
  phase.value = 'opening'
  snapshot.value = pending
  const releasePriority = beginForegroundPlayback()
  try {
    const stopped = await stopPlayback()
    if (!current()) return false
    const next = await openPlaybackAudio(entry, {
      current, generation: stopped?.generation, savedId: actions.saved.value?.recording_id,
      preparedSource: takePreparedSource(entry),
      phase: value => { phase.value = value },
      source: value => { actions.source.value = value },
    })
    if (!current()) return false
    if (next?.title && !next.error && next.state !== 'error') {
      snapshot.value = next
      return true
    }
    error.value = next?.error ? message(next.error) : 'musicPlaybackUnavailable'
  } catch (reason) {
    if (current()) error.value = message(reason)
  } finally {
    releasePriority()
    if (current()) phase.value = undefined
  }
  if (current()) snapshot.value = { ...pending, state: 'error' }
  return false
}

function toggleCurrent() {
  const state = snapshot.value?.state
  if (state !== 'playing' && state !== 'paused') return false
  void apply({ kind: state === 'playing' ? 'pause' : 'play' })
  return true
}

function toggleContextItem(item: ContextItem) {
  if (busy.value) return
  if (activeQueueId.value === item.id && toggleCurrent()) return
  return radio.play(item)
}

function playContext(tracks: PlaybackTrack[], index: number, shuffled?: boolean, listeningContext?: CollectionListeningContext) {
  if (busy.value) return
  radio.stop()
  if (shuffled !== undefined) {
    if (shuffle.value !== shuffled) sequence.toggleShuffle()
    index = shuffled ? Math.floor(Math.random() * tracks.length) : 0
  }
  const track = tracks[index]
  const previous = contextItems.value.find(item => item.id === activeQueueId.value)?.track.listeningContext
  const sameContext = previous?.id === listeningContext?.id && previous?.kind === listeningContext?.kind
  if (sameContext && shuffled === undefined && track && activeTrackKey.value === playbackTrackKey(track) && toggleCurrent()) return
  const item = playback.begin(listeningContext ? tracks.map(track => ({ ...track, listeningContext })) : tracks, index)
  if (item) return playContextItem(item)
}

function playQueueItem(id: string) {
  if (busy.value) return
  if (activeQueueId.value === id && toggleCurrent()) return
  playback.leave(id)
  const item = playback.items.value.find(item => item.id === id)
  if (item) return playContextItem(item)
}

function nextTrack() {
  void radio.next()
}

function previousTrack() {
  if (snapshot.value?.can_seek && snapshot.value.position_ms > 3000) void apply({ kind: 'seek', position_ms: 0 })
  else if (previousItem.value) void radio.play(previousItem.value)
}

watch(() => snapshot.value?.state, (state, previous) => {
  if (state !== 'ended' || previous === 'ended' || busy.value || document.querySelector('dialog[data-modal-blocking="true"][open]')) return
  if (repeat.value === 'one') void apply({ kind: 'play' })
  else void radio.next(true)
})

async function playerLike() {
  if (currentRecording.value && currentLike.value) {
    emit('toggleLike', currentRecording.value)
    return
  }
  try {
    await actions.submit('like')
  } catch {
    notify.error(t('likeSaveFailed'))
  }
}

async function playerDownload() {
  const title = snapshot.value?.title
  if (!title) return
  const target = actions.removal(title)
  if (actions.downloaded.value && target) {
    requestRemove({ id: target.recording_id, title: target.title })
    return
  }
  if (currentRecording.value) {
    downloadRecording(currentRecording.value)
    return
  }
  try {
    await actions.submit('download')
  } catch {
    notify.error(t('discoveryNoAudio'))
  }
}

function downloadRecording(recording: CatalogTrack) {
  if (downloadedIds.value.has(recording.id)) {
    requestRemove(recording)
    return
  }
  if (pendingIds.value.has(recording.id)) return
  albumDownloads?.enqueueTrack({ kind: 'catalog', track: recording })
}

function completeDownload(recording: CatalogTrack, manual: boolean) {
  if (disposed) return
  inventory.complete(recording.id)
  if (manual) notify.success(t('trackDownloaded', { title: recording.title }))
}

function openManagedTrack(item: DownloadItem) {
  if (busy.value) return
  if (activeRecordingId.value === item.recording_id && toggleCurrent()) return
  playback.leave()
  return update(nativeGeneration => openManagedAudio(item.recording_id, nativeGeneration), next => {
    openedTrack()
    if (next.title && !next.error) {
      activeTrackKey.value = `catalog:${item.recording_id}`
      activeArtist.value = item.artist ?? ''
      void readCatalogArtwork('recording', item.recording_id).then(image => {
        if (activeTrackKey.value === `catalog:${item.recording_id}`) setExternalArtwork(image ?? undefined)
      }).catch(() => {})
    }
  })
}

function seekLyrics(position_ms: number) {
  if (snapshot.value?.can_seek) void apply({ kind: 'seek', position_ms })
}

defineExpose({ expanded, recentTracks, lyricsWorkspace, seekLyrics, enqueueTrack, openRecording, openManagedTrack, requestRemove, playContext, playContextItem, playQueueItem, downloadRecording, completeDownload, startRadio: radio.start, radioView: radio.view, radioCanNext: radio.canNext, retryRadio: radio.retry, nextTrack, busy, phase, downloading, downloadedIds, downloadItems, queuedDownloads, pendingIds, activeRecordingId, activeQueueId, activeTrackKey, playing, toggleContextItem, contextItems })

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

watch([() => snapshot.value?.generation, () => snapshot.value?.title, artistLabel, () => currentRecording.value?.metadata?.album_title, phase], ([nativeGeneration, title, artist, album, preparing]) => {
  if (nativeGeneration === undefined || !title || preparing || !supported.value) return
  void controlAudio({ kind: 'metadata', generation: nativeGeneration, title, artist, album: album ?? '' }).catch(() => undefined)
})

onMounted(async () => {
  try {
    const runtime = await getNativeRuntime()
    if (disposed || runtime?.platform !== 'windows') return
    supported.value = true
    emit('available', true)
    inventory.start()
    timer = setInterval(poll, 400)
  } catch {
    // The local player is optional when no native runtime is available.
  }
})

onUnmounted(() => {
  disposed = true
  generation++
  clearInterval(timer)
  emit('available', false)
  if (supported.value) void stopPlayback().catch(() => undefined)
})
</script>

<template>
  <footer v-if="supported" id="local-player" :class="$style['local-player']" :aria-label="t('audioPlayer')">
    <PlayerPresentation
      v-model:expanded="expanded" :title="snapshot?.title" :artwork="artwork" :show-lyrics="panel === 'lyrics'"
      :lyrics-workspace="lyricsWorkspace" @seek="seekLyrics" @artwork-error="artwork = null"
    >
      <template #track>
        <button v-if="!expanded" id="player-artwork" type="button" :class="$style.artwork" :disabled="!snapshot?.title" :aria-label="t('audioExpandPlayer')" :title="t('audioExpandPlayer')" @click="expanded = true">
          <img v-if="artwork" :src="artwork" alt="" @error="artwork = null">
          <Music2 v-else :size="20" aria-hidden="true" />
        </button>
        <div :class="[$style.track, { [$style['expanded-track']]: expanded }]">
          <strong :title="snapshot?.title ?? t('audioNothingPlaying')">{{ snapshot?.title ?? t('audioNothingPlaying') }}</strong>
          <button v-if="artistLabel && currentMenuTarget && openTrackMenu && (currentRecording || actions.entry.value?.kind === 'discovery' || downloadDiscoveryId(actions.saved.value) || actions.saved.value?.discovery_artist_id)" type="button" :class="$style.artist" :title="artistLabel" @click="openTrackMenu(currentMenuTarget, 'artists')">{{ artistLabel }}</button>
          <span v-else-if="artistLabel" :title="artistLabel">{{ artistLabel }}</span>
          <span v-if="playbackStatus && snapshot?.title" :title="t(playbackStatus)" role="status">{{ t(playbackStatus) }}</span>
        </div>
      </template>
      <template #like>
        <UiIconButton
          v-if="snapshot?.title && canLike" id="player-like" compact :label="t('trackLike', { title: snapshot.title })"
          :pressed="liked" :disabled="busy || Boolean(phase) || likeSaving || currentLike?.conflict || Boolean(actions.submitting.value) || actions.likedPending.value" :class="$style.like"
          @click="playerLike"
        >
          <Heart :size="18" aria-hidden="true" />
        </UiIconButton>
      </template>
      <template #menu>
        <TrackMenuButton v-if="currentMenuTarget" :target="currentMenuTarget" />
      </template>
      <template #transport>
        <PlayerTransport
          :playing="snapshot?.state === 'playing'" :busy="busy" :can-play="Boolean(!phase && snapshot?.title && snapshot.state !== 'error' && snapshot.state !== 'loading')"
          :can-next="radio.active.value ? radio.canNext.value : Boolean(nextItem)" :can-previous="Boolean(previousItem || (snapshot?.can_seek && snapshot.position_ms > 3000))"
          :radio="radio.active.value"
          :shuffle="shuffle" :repeat="repeat" @toggle-play="apply({ kind: snapshot?.state === 'playing' ? 'pause' : 'play' })"
          @previous="previousTrack" @next="nextTrack" @toggle-shuffle="sequence.toggleShuffle" @cycle-repeat="sequence.cycleRepeat"
        />
      </template>
      <template #progress>
        <span :class="$style.time">{{ formatPlaybackTime(seekPreview ?? snapshot?.position_ms ?? 0) }}</span>
        <input
          id="audio-position" :class="$style.position" :style="{ '--range-fill': `${Math.min(100, 100 * (seekPreview ?? snapshot?.position_ms ?? 0) / Math.max(1, snapshot?.duration_ms ?? 0))}%` }" type="range" min="0" :max="snapshot?.duration_ms ?? 0"
          :value="seekPreview ?? snapshot?.position_ms ?? 0" :disabled="busy || !snapshot?.can_seek" :aria-label="t('audioPosition')"
          :aria-busy="snapshot?.state === 'loading' || undefined"
          @input="previewPosition" @change="changePosition" @pointercancel="seekPreview = undefined"
        >
        <span :class="$style.time">{{ snapshot?.duration_ms == null ? '—' : formatPlaybackTime(snapshot.duration_ms) }}</span>
      </template>
      <template #download>
        <TrackDownloadButton
          v-if="snapshot?.title && canDownload" id="player-download" compact :title="snapshot.title" :downloaded="actions.downloaded.value"
          :downloading="Boolean(actions.downloading.value || queuedCurrent)" :disabled="removing || Boolean(actions.submitting.value) || (actions.downloaded.value && (busy || downloading)) || (!currentRecording && (busy || Boolean(phase)))"
          @download="playerDownload"
        />
      </template>
      <template #actions>
        <UiIconButton v-if="lyricsText?.lines.length" id="toggle-lyrics" compact :label="t('lyricsPanel')" :pressed="panel === 'lyrics'" :aria-expanded="panel === 'lyrics'" aria-controls="lyrics-panel" @click="$emit('togglePanel', 'lyrics')">
          <MicVocal :size="17" aria-hidden="true" />
        </UiIconButton>
        <UiIconButton v-if="!expanded" id="toggle-playback-panel" compact :label="t('playbackPanel')" :pressed="panel === 'queue'" :aria-expanded="panel === 'queue'" aria-controls="playback-panel" @click="$emit('togglePanel', 'queue')">
          <ListMusic :size="18" aria-hidden="true" />
        </UiIconButton>
        <div v-if="snapshot?.title" :class="$style.volume">
          <Volume2 :size="17" aria-hidden="true" />
          <input
            id="audio-volume" type="range" min="0" max="100" :style="{ '--range-fill': `${Math.round(snapshot.volume * 100)}%` }" :value="Math.round(snapshot.volume * 100)" :disabled="busy || Boolean(phase)"
            :aria-label="t('audioVolume')" @change="changeVolume"
          >
        </div>
      </template>
    </PlayerPresentation>
    <RemoveDownloadDialog
      v-if="removalTarget" :title="removalTarget.title" :busy="removing"
      @keep="removalTarget = undefined" @remove="confirmRemove"
    />
  </footer>
</template>

<style module lang="scss" src="./LocalPlayer.module.scss" />
