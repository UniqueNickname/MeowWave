import type { CatalogTrack, DiscoveryTrack, ExternalTrack } from '../../../shared/platform'
import type { QueueItem } from './usePlaybackQueue'
import { computed, ref } from 'vue'
import { usePlaybackSequence } from './usePlaybackSequence'

export type PlaybackTrack =
  | { kind: 'catalog'; recording: CatalogTrack }
  | { kind: 'discovery'; track: DiscoveryTrack; artwork?: string }
  | { kind: 'external'; track: ExternalTrack }

export function playbackTrackKey(track: PlaybackTrack): string {
  if (track.kind === 'catalog') return `catalog:${track.recording.id}`
  if (track.kind === 'discovery') return `discovery:${track.track.id}`
  return `external:${track.track.provider}:${track.track.external_id}`
}

export interface ContextItem {
  id: string
  track: PlaybackTrack
}

export function usePlaybackContext(manual: () => QueueItem[]) {
  const context = ref<ContextItem[]>([])
  let serial = 0
  const items = computed<ContextItem[]>(() => context.value.length
    ? context.value
    : manual().map(item => ({ id: item.id, track: { kind: 'catalog', recording: item.recording } })))
  const sequence = usePlaybackSequence(() => items.value)

  function begin(tracks: PlaybackTrack[], index: number) {
    if (!tracks[index]) return undefined
    const prefix = `context:${++serial}:`
    context.value = tracks.map((track, offset) => ({ id: prefix + offset, track }))
    const item = context.value[index]!
    sequence.start(item.id)
    return item
  }

  function leave(id?: string) {
    context.value = []
    sequence.select(id)
  }

  return { context, items, sequence, begin, leave }
}
