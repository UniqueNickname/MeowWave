import type { ContextItem, usePlaybackContext } from '../../../entities/playback-queue'
import type { RadioLaunchSeed } from '../../../shared/platform/recommendations'
import type { RadioPreviewSelection } from './useRadioPreview'
import { computed, onScopeDispose, ref, shallowRef, watch } from 'vue'
import { playbackTrackKey } from '../../../entities/playback-queue'
import { collectionListeningContext } from '../../../shared/platform/audio'
import { nextRecommendationRadio, prepareDiscoveryRadioArtist, startRecommendationRadio, startRecommendationWave } from '../../../shared/platform/recommendations'
import { recommendationTracks } from './tracks'

type SessionSeed = RadioLaunchSeed | 'wave'

export interface RadioView {
  title?: string
  seedKind?: SessionSeed
  seedId?: string
  fixedSnapshot?: boolean
  snapshot?: { rows: ContextItem[]; revision: number; target: number; updatedAt?: string; cached: boolean; stationId?: string }
  status: 'idle' | 'starting' | 'ready' | 'refilling' | 'ended' | 'error'
  current?: ContextItem
  played: ContextItem[]
  upcoming: ContextItem[]
}

export function hasActiveRadioView(view?: RadioView): boolean {
  return Boolean(view && (view.current || ['starting', 'ready', 'refilling'].includes(view.status)))
}

export function useRadioPlayback(
  playback: ReturnType<typeof usePlaybackContext>,
  playOne: (item: ContextItem) => Promise<boolean>,
  failed: () => void,
) {
  let generation = 0
  let selection = 0
  const fixed = ref(false)
  const station = shallowRef<{ id: string; stationId?: string; revision: number; context: number; wave: boolean; operationId?: string }>()
  const launch = shallowRef<{ kind: SessionSeed; id: string; title?: string; prepare?: () => Promise<string> }>()
  const fixedView = shallowRef<RadioView['snapshot']>()
  const status = ref<RadioView['status']>('idle')
  const exhausted = ref(false)
  const played = shallowRef<ContextItem[]>([])
  const audible = shallowRef<ContextItem>()
  const preparing = shallowRef<ContextItem>()
  const skipped = shallowRef(new Set<string>())
  let refill: Promise<void> | undefined
  const { sequence, context, revision } = playback

  function stop() {
    generation++
    selection++
    station.value = undefined
    fixed.value = false
    fixedView.value = undefined
    launch.value = undefined
    status.value = 'idle'
    exhausted.value = false
    played.value = []
    audible.value = undefined
    preparing.value = undefined
    skipped.value = new Set()
    refill = undefined
  }

  function current() {
    return station.value?.context === revision.value ? station.value : undefined
  }

  const displayed = computed(() => preparing.value ?? audible.value)
  const upcoming = computed(() => {
    if (!current()) return []
    const completed = new Set(played.value.map(item => item.id))
    return sequence.upcomingItems.value.filter(item => !skipped.value.has(item.id)
      && !completed.has(item.id) && item.id !== audible.value?.id)
  })
  const view = computed<RadioView>(() => ({
    title: launch.value?.title,
    seedKind: launch.value?.kind,
    seedId: launch.value?.id || undefined,
    fixedSnapshot: fixed.value,
    snapshot: fixedView.value,
    status: status.value,
    current: displayed.value,
    played: played.value.filter(item => item.id !== displayed.value?.id),
    upcoming: upcoming.value,
  }))
  const active = computed(() => Boolean(current()))
  const canNext = computed(() => Boolean(upcoming.value.length || (current()?.wave && !exhausted.value && status.value !== 'error')))

  function finishTrack() {
    const item = audible.value
    if (!item) return
    const recent = [...played.value.filter(entry => entry.id !== item.id), item]
    played.value = current()?.wave ? recent.slice(-30) : recent
    audible.value = undefined
  }

  function settle() {
    if (!preparing.value && !audible.value && !upcoming.value.length && exhausted.value && status.value !== 'error') status.value = 'ended'
  }

  function fill(): Promise<void> | undefined {
    const active = current()
    if (!active?.wave || exhausted.value || status.value === 'error') return undefined
    if (refill) return refill
    const token = generation
    active.operationId ??= crypto.randomUUID()
    status.value = 'refilling'
    const pending = nextRecommendationRadio(active.id, active.revision, active.operationId).then((batch) => {
      if (token !== generation || current() !== active) return
      active.revision = batch.revision
      active.operationId = undefined
      const queued = new Set(context.value.map(item => playbackTrackKey(item.track)))
      const tracks = recommendationTracks(batch.items).filter(track => !queued.has(playbackTrackKey(track)))
      exhausted.value = batch.state !== 'ready' || tracks.length === 0
      status.value = 'ready'
      const listeningContext = collectionListeningContext('wave', active.id)
      for (const track of tracks) playback.enqueue(listeningContext ? { ...track, listeningContext } : track, false)
      settle()
    }).catch(() => {
      if (token !== generation || current() !== active) return
      status.value = 'error'
      failed()
    }).finally(() => {
      if (refill === pending) refill = undefined
    })
    refill = pending
    return pending
  }

  async function play(item: ContextItem, open = playOne, isCurrent = () => true) {
    if (!isCurrent()) return false
    const active = current()
    if (!active) return open(item)
    const operation = ++selection
    if (audible.value?.id !== item.id) finishTrack()
    const localOnly = item.track.kind === 'catalog' && item.track.localOnly
    let next: ContextItem | undefined = localOnly ? item : (context.value.find(row => row.id === item.id) ?? item)
    while (next) {
      if (current() !== active || operation !== selection || !isCurrent()) return false
      sequence.select(next.id)
      preparing.value = next
      let playing: boolean
      try {
        const track = next.track
        playing = await open(localOnly && track.kind === 'catalog'
          ? { ...next, track: { ...track, localOnly: true, searchUnregistered: false } }
          : next)
      } finally {
        if (current() === active && operation === selection) preparing.value = undefined
      }
      if (current() !== active || operation !== selection || !isCurrent()) return false
      if (playing) {
        skipped.value = new Set([...skipped.value].filter(id => id !== next?.id))
        audible.value = next
        if (status.value === 'ended') status.value = 'ready'
        if (upcoming.value.length < 3) void fill()
        return true
      }
      skipped.value = new Set([...skipped.value, next.id])
      if (audible.value?.id === next.id) finishTrack()
      if (!upcoming.value.length) await fill()
      next = upcoming.value[0]
    }
    if (current() === active && operation === selection) settle()
    return false
  }

  async function next(ended = false, open = playOne, isCurrent = () => true) {
    if (!isCurrent()) return false
    if (status.value === 'starting') return false
    const active = current()
    if (!active) return sequence.nextItem.value ? open(sequence.nextItem.value) : false
    if (ended) finishTrack()
    const operation = selection
    if (!upcoming.value.length) await fill()
    if (current() !== active || operation !== selection || !isCurrent()) return false
    if (upcoming.value[0]) return play(upcoming.value[0], open, isCurrent)
    settle()
    return false
  }

  async function start(kind: SessionSeed, id: string, title?: string, refresh?: boolean, prepare?: () => Promise<string>, preview?: RadioPreviewSelection) {
    stop()
    launch.value = { kind, id, title, prepare }
    status.value = 'starting'
    const token = generation
    const previous = revision.value
    try {
      if (prepare) {
        id = await prepare()
        if (token !== generation || previous !== revision.value) return
        launch.value = { kind, id, title }
      }
      if (kind === 'discovery_artist' && !preview) {
        id = await prepareDiscoveryRadioArtist(id)
        if (token !== generation || previous !== revision.value) return
        kind = 'artist'
      }
      const operation = crypto.randomUUID()
      const batch = preview?.batch ?? (kind === 'wave'
        ? await startRecommendationWave(operation)
        : refresh
        ? await startRecommendationRadio(kind === 'discovery_artist' ? 'artist' : kind, id, operation, true)
        : await startRecommendationRadio(kind === 'discovery_artist' ? 'artist' : kind, id, operation))
      if (token !== generation || previous !== revision.value) return
      fixed.value = batch.snapshot_revision !== undefined
      exhausted.value = kind !== 'wave' || batch.state === 'exhausted'
      const tracks = recommendationTracks(batch.items).map((track) => {
        if (track.kind !== 'catalog' || !fixed.value) return track
        return {
          ...track, deferSourceSearch: true,
          ...(batch.cached || preview?.available ? { localOnly: true, searchUnregistered: false } : {}),
        }
      })
      const listeningContext = kind === 'wave' ? collectionListeningContext('wave', batch.id) : collectionListeningContext('radio', batch.station_id)
      const entries = listeningContext ? tracks.map(track => ({ ...track, listeningContext })) : tracks
      const eligible = entries.flatMap((track, index) => !preview?.available
        || (track.kind === 'catalog' && preview.available.has(track.recording.id)) ? [index] : [])
      const index = preview?.index ?? eligible[preview?.shuffled ? Math.floor(Math.random() * eligible.length) : 0]
      const first = index !== undefined && eligible.includes(index) ? playback.begin(entries, index) : undefined
      if (batch.snapshot_revision !== undefined) {
        fixedView.value = {
          rows: [...context.value].slice(0, entries.length),
          revision: batch.snapshot_revision,
          target: batch.target_size ?? entries.length,
          updatedAt: batch.snapshot_updated_at,
          cached: batch.cached === true,
          stationId: batch.station_id,
        }
      }
      if (!first) {
        status.value = 'ended'
        return
      }
      if (sequence.shuffle.value !== Boolean(preview?.shuffled)) sequence.toggleShuffle()
      if (preview?.available) skipped.value = new Set(context.value.filter((_, i) => !eligible.includes(i)).map(row => row.id))
      sequence.repeat.value = 'off'
      station.value = { id: batch.id, stationId: batch.station_id, revision: batch.revision, context: revision.value, wave: kind === 'wave' }
      status.value = 'ready'
      await play(first)
    } catch {
      if (token === generation && previous === revision.value) {
        status.value = 'error'
        failed()
      }
    }
  }

  function startPrepared(title: string | undefined, prepare: () => Promise<string>) {
    return start('recording', '', title, undefined, prepare)
  }

  async function replay(shuffle: boolean, available?: ReadonlySet<string>) {
    const active = current()
    const snapshot = fixedView.value
    if (!active || !snapshot || !snapshot.rows.length) return
    const playable = snapshot.rows.flatMap(({ track }, index) =>
      !available || (track.kind === 'catalog' && available.has(track.recording.id)) ? [index] : [])
    const index = playable[shuffle ? Math.floor(Math.random() * playable.length) : 0]
    if (index === undefined) return
    selection++
    played.value = []
    audible.value = undefined
    preparing.value = undefined
    if (sequence.shuffle.value !== shuffle) sequence.toggleShuffle()
    const tracks = snapshot.rows.map(({ track }) => available && track.kind === 'catalog'
      ? { ...track, localOnly: true, searchUnregistered: false }
      : track)
    const first = playback.begin(tracks, index)
    if (!first) return
    active.context = revision.value
    fixedView.value = { ...snapshot, rows: snapshot.rows.map((row, offset) => ({ ...row, id: context.value[offset]!.id })) }
    skipped.value = new Set(available
      ? context.value.filter(({ track }) => track.kind !== 'catalog' || !available.has(track.recording.id)).map(({ id }) => id)
      : [])
    status.value = 'ready'
    await play(first)
  }

  function retry() {
    if (status.value !== 'error' && status.value !== 'ended') return
    if (launch.value?.prepare) {
      void startPrepared(launch.value.title, launch.value.prepare)
    } else if (fixed.value && launch.value) {
      const { kind, id, title } = launch.value
      if (current()) void replay(false)
      else void start(kind, id, title)
    } else if (status.value === 'ended' && launch.value?.kind === 'wave') {
      void start('wave', '', launch.value.title)
    } else if (current()) {
      exhausted.value = false
      status.value = 'ready'
      if (audible.value) void fill()
      else void next()
    } else if (launch.value) {
      const { kind, id, title } = launch.value
      void start(kind, id, title)
    }
  }

  watch(revision, () => {
    if (status.value === 'starting' || (station.value && !current())) stop()
  })
  onScopeDispose(stop)

  const startWave = (title: string) => start('wave', '', title)

  return { start, startWave, startPrepared, stop, next, play, replay, retry, view, active, canNext }
}
