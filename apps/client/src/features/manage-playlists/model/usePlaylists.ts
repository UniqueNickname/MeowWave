import type {Playlist} from '../../../shared/platform';
import { onScopeDispose, ref, watch } from 'vue'
import { createPlaylist,  readPlaylists } from '../../../shared/platform'

export function usePlaylists(enabled: () => boolean, onExpired: () => void, updateLibrary: () => Promise<void>) {
  const items = ref<Playlist[]>([])
  const cursor = ref<string | null>(null)
  const cached = ref(false)
  const loading = ref(false)
  const loadFailed = ref(false)
  const creating = ref(false)
  const createFailed = ref(false)
  let generation = 0
  let pending: { id: string; title: string; operationId: string } | undefined

  onScopeDispose(() => { generation++ })

  async function load(reset = false) {
    if (!enabled() || loading.value) return
    const request = generation
    loading.value = true
    loadFailed.value = false
    try {
      const page = await readPlaylists(reset ? null : cursor.value)
      if (request !== generation) return
      if (reset) items.value = []
      const known = new Set(items.value.map(({ id }) => id))
      items.value.push(...page.items.filter(({ id }) => !known.has(id)))
      cursor.value = page.next_cursor
      cached.value = page.cached === true
    } catch (reason) {
      if (request !== generation) return
      if (reset && reason === 'SERVER_UNREACHABLE') {
        items.value = items.value.filter((item) => !item.creation_status)
        cursor.value = null
      }
      loadFailed.value = true
      if (reason === 'AUTH_SESSION_EXPIRED') onExpired()
    } finally {
      if (request === generation) loading.value = false
    }
  }

  async function create(title: string): Promise<boolean> {
    const label = title.trim()
    if (!enabled() || creating.value || !label) return false
    const request = generation
    if (pending?.title !== label) {
      pending = { id: crypto.randomUUID(), title: label, operationId: crypto.randomUUID() }
    }
    const { id, operationId } = pending
    creating.value = true
    createFailed.value = false
    try {
      const playlist = await createPlaylist({ id, title: label }, operationId, cached.value)
      if (request !== generation) return false
      items.value = [playlist, ...items.value.filter((item) => item.id !== playlist.id)]
      if (playlist.creation_status) {
        cached.value = true
        loadFailed.value = false
        if (cursor.value) {
          cursor.value = null
          void load(true)
        }
        if (playlist.creation_status === 'pending' && navigator.onLine) void updateLibrary().catch(() => undefined)
      }
      pending = undefined
      return true
    } catch (reason) {
      if (request !== generation) return false
      createFailed.value = true
      if (reason === 'AUTH_SESSION_EXPIRED') onExpired()
      return false
    } finally {
      if (request === generation) creating.value = false
    }
  }

  function update(playlist: Playlist) {
    items.value = items.value.map((item) => item.id === playlist.id ? playlist : item)
  }

  watch(enabled, (active) => {
    generation++
    items.value = []
    cursor.value = null
    cached.value = false
    loading.value = false
    loadFailed.value = false
    creating.value = false
    createFailed.value = false
    pending = undefined
    if (active) void load()
  }, { immediate: true })

  return { items, cursor, cached, load, loading, loadFailed, create, creating, createFailed, update }
}
