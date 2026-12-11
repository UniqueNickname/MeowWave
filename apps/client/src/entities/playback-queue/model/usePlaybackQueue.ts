import type { CatalogTrack } from '../../../shared/platform'
import { computed, ref, watch } from 'vue'
import { readPreference, writePreference } from '../../../shared/preferences'

const trailingSlashes = /\/+$/

export interface QueueItem {
  id: string
  recording: CatalogTrack
}

function isQueueItem(value: unknown): value is QueueItem {
  if (!value || typeof value !== 'object') return false
  const { id, recording } = value as Partial<QueueItem>
  return typeof id === 'string'
    && !!recording
    && typeof recording.id === 'string'
    && typeof recording.title === 'string'
    && typeof recording.version_kind === 'string'
    && (recording.duration_ms === undefined || (Number.isFinite(recording.duration_ms) && recording.duration_ms >= 0))
    && Array.isArray(recording.artists)
    && recording.artists.every((artist) => !!artist && typeof artist.id === 'string' && typeof artist.name === 'string')
}

function readQueue(key: string): QueueItem[] {
  const data = readPreference(key)
  if (data === null) return []
  try {
    const stored: unknown = JSON.parse(data)
    return Array.isArray(stored) ? stored.filter(isQueueItem) : []
  } catch {
    return []
  }
}

export function usePlaybackQueue(scope: () => { serverUrl: string; userId: string }) {
  const key = computed(() => {
    const { serverUrl, userId } = scope()
    return `meowwave.queue.v1.${JSON.stringify([serverUrl.trim().replace(trailingSlashes, ''), userId])}`
  })
  const items = ref<QueueItem[]>([])
  const saveFailed = ref(false)

  watch(key, (current) => {
    items.value = readQueue(current)
    saveFailed.value = false
  }, { immediate: true, flush: 'sync' })

  function save(next: QueueItem[]) {
    items.value = next
    saveFailed.value = !writePreference(key.value, JSON.stringify(next))
  }

  function add(recording: CatalogTrack, next = false) {
    const item = { id: crypto.randomUUID(), recording }
    save(next ? [item, ...items.value] : [...items.value, item])
  }

  function remove(id: string) {
    save(items.value.filter((item) => item.id !== id))
  }

  function move(id: string, direction: -1 | 1) {
    const index = items.value.findIndex((item) => item.id === id)
    const target = index + direction
    if (index < 0 || target < 0 || target >= items.value.length) return
    const next = [...items.value]
    const [item] = next.splice(index, 1)
    next.splice(target, 0, item!)
    save(next)
  }

  return { items, saveFailed, add, remove, move }
}
