import type { ContextItem, PlaybackTrack, QueueItem, TrackMenuTarget } from '../../../entities/playback-queue'
import type { useDownloadInventory } from '../../../features/manage-downloads'
import type { Messages } from '../../../shared/i18n'
import type { AudioAction, AudioSnapshot, CatalogTrack, CollectionListeningContext, DownloadItem } from '../../../shared/platform'
import type { PlaybackPhase } from './openPlaybackAudio'
import type { PlaybackEngine } from './playbackEngine'
import { computed, onScopeDispose, ref, watch } from 'vue'
import { playbackTrackKey, trackMenuTarget, useDiscoveryCredits, usePlaybackContext, useRecentPlayback } from '../../../entities/playback-queue'
import { useLyricsWorkspace } from '../../../features/lyrics'
import { useRadioPlayback } from '../../../features/recommendations'
import { readCatalogArtwork } from '../../../shared/platform/catalog'
import { beginForegroundPlayback } from '../../../shared/platform/playbackPriority'
import { buildLyricsQuery } from './buildLyricsQuery'
import { pendingTrack } from './pendingTrack'
import { message } from './playbackErrors'
import { createPlaybackEvents } from './playbackEvents'
import { usePlayerArtwork } from './usePlayerArtwork'
import { usePlayerTrackActions } from './usePlayerTrackActions'
import { usePlayerVolume } from './usePlayerVolume'
import { useQueueSourcePrefetch } from './useQueueSourcePrefetch'

interface Options {
  profile: () => string
  queueItems: () => QueueItem[]
  libraryRevision: () => number
  blocked: () => boolean
  failed: (key: keyof Messages) => void
}

/** The profile session owns one controller; presentation only subscribes and sends commands. */
export function usePlaybackController(
  options: Options,
  inventory: ReturnType<typeof useDownloadInventory>,
  engine: PlaybackEngine,
) {
  const playback = usePlaybackContext(() => options.queueItems())
  const { context: contextItems, sequence } = playback
  const { currentId: activeQueueId, shuffle, repeat, nextItem, previousItem } = sequence
  const supported = ref(false)
  const snapshot = ref<AudioSnapshot>()
  const busy = ref(false)
  const phase = ref<PlaybackPhase>()
  const error = ref<keyof Messages>()
  const playbackError = computed(() => error.value ?? (snapshot.value?.error ? message(snapshot.value.error) : snapshot.value?.state === 'error' ? 'audioPlaybackFailed' : undefined))
  const playbackStatus = computed<keyof Messages | undefined>(() => phase.value === 'searching' ? 'audioSearching'
    : phase.value ? 'audioPreparing' : snapshot.value?.state === 'loading' ? 'audioBuffering' : playbackError.value)
  const activeRecording = ref<CatalogTrack>()
  const activeTrackKey = ref<string>()
  const playing = computed(() => snapshot.value?.state === 'playing')
  const activeRecordingId = computed(() => activeTrackKey.value?.startsWith('catalog:') ? activeTrackKey.value.slice(8) : undefined)
  const activeArtist = ref('')
  const { downloadedIds, downloadItems } = inventory
  const { takePreparedSource } = useQueueSourcePrefetch(playback, () => ({
    profile: options.profile(), downloaded: downloadedIds.value, downloads: downloadItems.value,
    generation: supported.value && !phase.value && snapshot.value?.title && !snapshot.value.error
      && snapshot.value.state === 'playing' ? snapshot.value.generation : undefined,
  }), engine.prepare)
  const actions = usePlayerTrackActions(inventory, () => activeRecording.value, () => activeTrackKey.value, () => options.libraryRevision())
  const currentRecording = actions.recording
  // Polling can repeat the same failure; notify only when it changes.
  watch(playbackError, (key) => {
    if (key) options.failed(key)
  })
  const recent = useRecentPlayback(() => options.profile())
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
  let disposed = false
  function enqueueTrack(track: PlaybackTrack, next: boolean) {
    if (disposed) return
    const current = currentMenuTarget.value?.track
    if (!sequence.currentId.value && current) {
      playback.begin([current], 0)
    }
    playback.enqueue(track, next)
  }
  const radio = useRadioPlayback(playback, playContextItem, () => options.failed('recommendationRadioError'))
  const lyricsQuery = computed(() => !phase.value && snapshot.value?.title && !snapshot.value.error ? buildLyricsQuery(snapshot.value, currentRecording.value, actions.entry.value, actions.saved.value) : undefined)
  const lyricsPosition = computed(() => ({
    position_ms: snapshot.value?.position_ms ?? 0,
    duration_ms: snapshot.value?.duration_ms ?? undefined,
    user_offset_ms: 0,
    playing: !busy.value && !phase.value && snapshot.value?.state === 'playing',
    can_seek: snapshot.value?.can_seek === true,
  }))
  const lyricsWorkspace = useLyricsWorkspace(lyricsQuery, lyricsPosition, options.profile)
  let generation = 0
  let timer: ReturnType<typeof setInterval> | undefined
  const stopPlayback = engine.stop
  const volume = usePlayerVolume({ profile: options.profile, write: value => engine.control({ kind: 'volume', value }), failed: reason => options.failed(message(reason)) })
  const events = createPlaybackEvents({
    profile: () => options.profile(), generation: () => generation, snapshot: () => snapshot.value,
    busy: () => busy.value || Boolean(phase.value),
    blocked: options.blocked,
    read: media_ack => volume.sample(() => engine.control({ kind: 'snapshot', ...(media_ack ? { media_ack } : {}) })),
    publish: next => { snapshot.value = next },
    repeat: () => repeat.value, play: () => apply({ kind: 'play' }),
    next: (ended, current) => advance(ended, current, ended ? 'ended' : 'command'),
    previous: current => previousTrack(current),
    failed: reason => { error.value = message(reason) },
    overflow: () => options.failed('audioMediaCommandOverflow'),
  })

  async function update(run: (nativeGeneration?: number) => Promise<AudioSnapshot | null>, opened?: (next: AudioSnapshot) => void) {
    if (busy.value || !supported.value || disposed) return false
    if (opened) events.reset()
    const request = ++generation
    busy.value = true
    error.value = undefined
    const switching = Boolean(phase.value)
    phase.value = undefined
    try {
      const stopped = switching ? await stopPlayback() : undefined
      if (request !== generation) return false
      const next = await volume.sample(() => run(stopped?.generation))
      if (request === generation && next) {
        events.accept(next)
        opened?.(next)
        return Boolean(next.title && !next.error && next.state !== 'error')
      }
      return false
    } catch (reason) {
      if (request === generation) error.value = message(reason)
      if (reason === 'AUDIO_LINK_STORAGE_UNAVAILABLE') {
        // The file may have opened before saving its association failed.
        const current = await volume.sample(() => engine.control({ kind: 'snapshot' })).catch(() => undefined)
        if (request === generation && current) {
          events.accept(current)
          openedTrack()
          return Boolean(current.title && !current.error && current.state !== 'error')
        }
      }
      return false
    } finally {
      if (request === generation) busy.value = false
    }
  }
  function apply(action: Exclude<AudioAction, { kind: 'volume' }>) {
    if (phase.value) return Promise.resolve(false)
    return update(() => engine.control(action))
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
    if (busy.value || disposed) return
    playback.leave(queueId)
    return update(() => engine.openRecording(recording.id), next => openedTrack(next.title && !next.error ? recording : undefined, next.title && !next.error ? queueId : undefined))
  }

  async function playContextItem(item: ContextItem, media?: 'ended' | 'command') {
    if (busy.value || !supported.value || disposed) return false
    const mediaFrom = media === 'command' ? snapshot.value?.track_id : undefined
    events.reset(Boolean(media))
    const request = ++generation
    const owner = options.profile()
    const current = () => !disposed && request === generation && options.profile() === owner
    const entry = item.track
    const pending = pendingTrack(entry, volume.value.value)
    openedTrack(entry.kind === 'catalog' ? entry.recording : undefined, item.id)
    activeTrackKey.value = playbackTrackKey(entry)
    actions.select(entry)
    if (entry.kind === 'discovery') {
      activeArtist.value = entry.track.artist.name
      setExternalArtwork(entry.artwork ?? entry.track.album?.artwork ?? undefined)
    } else if (entry.kind === 'external') {
      activeArtist.value = entry.track.channel ?? ''
    }
    error.value = undefined
    phase.value = 'opening'
    events.accept(pending)
    const releasePriority = beginForegroundPlayback()
    try {
      const stopped = await stopPlayback(mediaFrom)
      if (!current()) return false
      const next = await volume.sample(() => engine.openTrack(entry, {
        current, generation: stopped?.generation, savedId: actions.saved.value?.recording_id,
        preparedSource: takePreparedSource(entry),
        phase: value => { if (current()) phase.value = value },
        source: value => { if (current()) actions.source.value = value },
      }))
      if (!current()) return false
      if (next?.title && !next.error && next.state !== 'error') {
        events.accept(next)
        sequence.markPlayed(item.id)
        return true
      }
      error.value = next?.error ? message(next.error) : 'musicPlaybackUnavailable'
    } catch (reason) {
      if (current()) error.value = message(reason)
    } finally {
      releasePriority()
      if (current()) phase.value = undefined
    }
    if (current()) events.accept({ ...pending, state: 'error' }, Boolean(media))
    return false
  }

  function toggleCurrent() {
    const state = snapshot.value?.state
    if (state !== 'playing' && state !== 'paused') return false
    void apply({ kind: state === 'playing' ? 'pause' : 'play' })
    return true
  }

  function toggleContextItem(item: ContextItem) {
    if (busy.value || disposed) return
    if (activeQueueId.value === item.id && toggleCurrent()) return
    return radio.play(item)
  }

  function playContext(tracks: PlaybackTrack[], index: number, shuffled?: boolean, listeningContext?: CollectionListeningContext) {
    if (busy.value || disposed) return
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
    if (busy.value || disposed) return
    if (activeQueueId.value === id && toggleCurrent()) return
    if (contextItems.value.length) playback.leave(id)
    const item = playback.items.value.find(item => item.id === id)
    if (item) return playContextItem(item)
  }

  async function advance(ended = false, current = () => true, media?: 'ended' | 'command') {
    if (disposed || busy.value || !current()) return false
    if (radio.active.value) return radio.next(ended, item => playContextItem(item, media), current)
    const owner = options.profile()
    const attempted = new Set<string>()
    let request = generation
    const valid = () => !disposed && options.profile() === owner && generation === request && current()
    while (valid() && nextItem.value && !attempted.has(nextItem.value.id)) {
      const item = nextItem.value
      attempted.add(item.id)
      const opened = playContextItem(item, media)
      if (generation !== request + 1) return false
      request = generation
      if (await opened) return true
      if (!valid()) return false
      sequence.skip(item.id)
      // In normal manual playback the failed row stays selected so the user
      // can retry or choose a local file, as before. Next still moves past it.
      if (!ended && !shuffle.value) return false
    }
    return false
  }

  function nextTrack() {
    return advance()
  }

  const displayedContext = computed(() => {
    if (!contextItems.value.length) return []
    if (!radio.active.value) return sequence.displayItems.value
    const { played, current, upcoming } = radio.view.value
    return [...played, ...(current ? [current] : []), ...upcoming]
  })
  const displayedManual = computed(() => {
    const entries = options.queueItems()
    if (contextItems.value.length || !shuffle.value) return entries
    const byId = new Map(entries.map(item => [item.id, item]))
    return sequence.displayItems.value.flatMap(({ id }) => {
      const item = byId.get(id)
      return item ? [item] : []
    })
  })

  function moveShuffledManual(id: string, direction: -1 | 1) {
    if (!shuffle.value || contextItems.value.length) return false
    sequence.move(id, direction)
    return true
  }

  function previousTrack(current?: () => boolean) {
    if (disposed || (current && !current())) return
    if (snapshot.value?.can_seek && snapshot.value.position_ms > 3000) return apply({ kind: 'seek', position_ms: 0 })
    if (previousItem.value) return current ? radio.play(previousItem.value, item => playContextItem(item, 'command'), current) : radio.play(previousItem.value)
  }

  function openManagedTrack(item: DownloadItem) {
    if (busy.value || disposed) return
    if (activeRecordingId.value === item.recording_id && toggleCurrent()) return
    playback.leave()
    return update(nativeGeneration => engine.openManaged(item.recording_id, nativeGeneration), next => {
      openedTrack()
      if (next.title && !next.error) {
        activeTrackKey.value = `catalog:${item.recording_id}`
        activeArtist.value = item.artist ?? ''
        void readCatalogArtwork('recording', item.recording_id).then(image => {
          if (!disposed && activeTrackKey.value === `catalog:${item.recording_id}`) setExternalArtwork(image ?? undefined)
        }).catch(() => {})
      }
    })
  }

  function seekLyrics(position_ms: number) {
    if (snapshot.value?.can_seek) void apply({ kind: 'seek', position_ms })
  }
  watch([() => snapshot.value?.generation, () => snapshot.value?.title, artistLabel, () => currentRecording.value?.metadata?.album_title, phase], ([nativeGeneration, title, artist, album, preparing]) => {
    if (nativeGeneration === undefined || !title || preparing || !supported.value) return
    void engine.control({ kind: 'metadata', generation: nativeGeneration, title, artist, album: album ?? '' }).catch(() => undefined)
  })

  async function start() {
    if (disposed || supported.value) return
    try {
      if (!await engine.available() || disposed || supported.value) return
      supported.value = true
      timer = setInterval(events.poll, 400)
    } catch {
      // Playback is optional when no supported native runtime is available.
    }
  }

  function detach() {
    if (disposed) return
    disposed = true
    volume.dispose()
    generation++
    events.reset()
    clearInterval(timer)
  }

  // Only the profile owner calls this. Disposing presentation is not a stop.
  let closing: Promise<unknown> | undefined
  function endSession() {
    detach()
    return closing ??= supported.value ? stopPlayback() : Promise.resolve()
  }
  onScopeDispose(detach)

  return {
    supported, snapshot, volume, busy, phase, playbackStatus, playing, activeRecordingId, activeQueueId, activeTrackKey,
    contextItems, displayedContext, displayedManual, moveShuffledManual, recentTracks, currentRecording, currentMenuTarget, artistLabel, artwork, actions, lyricsWorkspace,
    shuffle, repeat, nextItem, previousItem, radioActive: radio.active, radioView: radio.view, radioCanNext: radio.canNext,
    apply, seekLyrics, enqueueTrack, openRecording, openManagedTrack, playContext,
    playContextItem: (item: ContextItem) => playContextItem(item), playQueueItem,
    toggleContextItem, nextTrack, previousTrack: () => previousTrack(), toggleShuffle: sequence.toggleShuffle, cycleRepeat: sequence.cycleRepeat,
    startRadio: radio.start, startWave: radio.startWave, startPreparedRadio: radio.startPrepared, retryRadio: radio.retry, replayRadio: radio.replay, start, endSession,
  }
}

export type PlaybackController = ReturnType<typeof usePlaybackController>
