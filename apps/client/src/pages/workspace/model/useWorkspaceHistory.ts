import type { CatalogView, Playlist } from '../../../shared/platform'
import type { WorkspaceSection } from './section'
import { computed, ref, shallowRef } from 'vue'

export interface WorkspaceLocation {
  section: WorkspaceSection
  view: CatalogView
  playlist?: Playlist
}

function key(location: WorkspaceLocation) {
  if (location.section !== 'catalog') return location.section
  return location.playlist ? `playlist:${location.playlist.id}` : JSON.stringify(location.view)
}

export function useWorkspaceHistory() {
  const entries = shallowRef<WorkspaceLocation[]>([])
  const index = ref(-1)

  function record(location: WorkspaceLocation) {
    const current = entries.value[index.value]
    if (current && key(current) === key(location)) return
    const next = [...entries.value.slice(0, index.value + 1), location].slice(-100)
    entries.value = next
    index.value = next.length - 1
  }

  function go(direction: -1 | 1) {
    const next = index.value + direction
    if (next < 0 || next >= entries.value.length) return undefined
    index.value = next
    return entries.value[next]
  }

  function reset() {
    entries.value = []
    index.value = -1
  }

  return {
    record, go, reset,
    canBack: computed(() => index.value > 0),
    canForward: computed(() => index.value >= 0 && index.value < entries.value.length - 1),
  }
}
