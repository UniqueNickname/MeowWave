import type { CatalogTrack, CollectionListeningContext, DiscoveryTrack, ExternalTrack } from '../../../shared/platform'
import type { QueueItem } from './usePlaybackQueue'
import { computed, ref } from 'vue'
import { usePlaybackSequence } from './usePlaybackSequence'

export type PlaybackTrack = (
  | { kind: 'catalog'; recording: CatalogTrack; searchUnregistered?: boolean; deferSourceSearch?: boolean; localOnly?: boolean; album?: string; discoveryArtwork?: string }
  | { kind: 'discovery'; track: DiscoveryTrack; artwork?: string }
  | { kind: 'external'; track: ExternalTrack }
) & { listeningContext?: CollectionListeningContext }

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
  const revision = ref(0)
  let serial = 0
  const items = computed<ContextItem[]>(() => context.value.length
    ? context.value
    : manual().map(item => ({ id: item.id, track: { kind: 'catalog', recording: item.recording } })))
  const sequence = usePlaybackSequence(() => items.value)

  function begin(tracks: PlaybackTrack[], index: number) {
    if (!tracks[index]) return undefined
    revision.value++
    const prefix = `context:${++serial}:`
    context.value = tracks.map((track, offset) => ({ id: prefix + offset, track }))
    const item = context.value[index]!
    sequence.start(item.id)
    return item
  }

  function enqueue(track: PlaybackTrack, next: boolean) {
    const active = sequence.currentId.value
    const list = [...items.value]
    const item = { id: `context:queued:${++serial}`, track }
    const index = active ? list.findIndex(entry => entry.id === active) : -1
    list.splice(next ? index + 1 : list.length, 0, item)
    context.value = list
    if (next) sequence.prioritize(item.id)
  }

  function leave(id?: string) {
    revision.value++
    context.value = []
    sequence.select(id)
  }

  return { context, items, sequence, revision, begin, enqueue, leave }
}
