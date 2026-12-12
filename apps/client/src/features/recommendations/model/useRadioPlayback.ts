import type { ContextItem, usePlaybackContext } from '../../../entities/playback-queue'
import type { RadioLaunchSeed } from '../../../shared/platform/recommendations'
import { onScopeDispose, watch } from 'vue'
import { playbackTrackKey } from '../../../entities/playback-queue'
import { nextRecommendationRadio, prepareDiscoveryRadioArtist, startRecommendationRadio } from '../../../shared/platform/recommendations'
import { recommendationTracks } from './tracks'

export function useRadioPlayback(
  playback: ReturnType<typeof usePlaybackContext>,
  playOne: (item: ContextItem) => Promise<boolean>,
  failed: () => void,
) {
  let generation = 0
  let station: { id: string; revision: number; context: number; exhausted: boolean } | undefined
  let refill: Promise<void> | undefined
  const { sequence, context, revision } = playback

  function stop() {
    generation++
    station = undefined
    refill = undefined
  }

  function current() {
    return station?.context === revision.value ? station : undefined
  }

  function fill(): Promise<void> | undefined {
    const active = current()
    if (!active || active.exhausted) return undefined
    if (refill) return refill
    const token = generation
    const operationId = crypto.randomUUID()
    const pending = nextRecommendationRadio(active.id, active.revision, operationId).then((batch) => {
      if (token !== generation || current() !== active) return
      active.revision = batch.revision
      const queued = new Set(context.value.map(item => playbackTrackKey(item.track)))
      const tracks = recommendationTracks(batch.items).filter(track => !queued.has(playbackTrackKey(track)))
      active.exhausted = batch.state !== 'ready' || tracks.length === 0
      for (const track of tracks) playback.enqueue(track, false)
    }).catch(() => {
      if (token !== generation || current() !== active) return
      active.exhausted = true
      failed()
    }).finally(() => {
      if (refill === pending) refill = undefined
    })
    refill = pending
    return pending
  }

  async function play(item: ContextItem) {
    const active = current()
    if (!active) return playOne(item)
    const attempted = new Set<string>()
    let next: ContextItem | undefined = item
    while (next && current() === active && !attempted.has(next.id)) {
      attempted.add(next.id)
      if (await playOne(next)) return true
      if (current() !== active) break
      if (!sequence.nextItem.value) await fill()
      next = sequence.nextItem.value
    }
    return false
  }

  async function next() {
    const active = current()
    if (!sequence.nextItem.value && active) await fill()
    if (current() === active && sequence.nextItem.value) return play(sequence.nextItem.value)
    return false
  }

  async function start(kind: RadioLaunchSeed, id: string) {
    stop()
    const token = generation
    const previous = revision.value
    try {
      if (kind === 'discovery_artist') {
        id = await prepareDiscoveryRadioArtist(id)
        if (token !== generation || previous !== revision.value) return
        kind = 'artist'
      }
      const batch = await startRecommendationRadio(kind, id, crypto.randomUUID())
      if (token !== generation || previous !== revision.value) return
      const tracks = recommendationTracks(batch.items)
      if (!tracks.length) {
        failed()
        return
      }
      if (sequence.shuffle.value) sequence.toggleShuffle()
      const first = playback.begin(tracks, 0)
      if (!first) return
      station = { id: batch.id, revision: batch.revision, context: revision.value, exhausted: false }
      void play(first)
    } catch {
      if (token === generation && previous === revision.value) failed()
    }
  }

  watch([sequence.currentId, () => context.value.length], ([active]) => {
    const index = context.value.findIndex(item => item.id === active)
    if (index >= 0 && context.value.length - index - 1 < 3) void fill()
  })
  onScopeDispose(stop)

  return { start, stop, next, play }
}
