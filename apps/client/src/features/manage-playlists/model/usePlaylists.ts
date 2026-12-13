import type {Playlist} from '../../../shared/platform';
import { onScopeDispose, ref, watch } from 'vue'
import { createPlaylist, deletePlaylist, readPlaylists, requiresProfileRefresh } from '../../../shared/platform'

export function usePlaylists(enabled: () => boolean, onExpired: () => void, updateLibrary: () => Promise<void>) {
  const items = ref<Playlist[]>([])
  const cursor = ref<string | null>(null)
  const cached = ref(false)
  const loading = ref(false)
  const loadFailed = ref(false)
  const creating = ref(false)
  const createFailed = ref(false)
  let generation = 0
  let listRequest = 0
  let pending: { id: string; title: string; description?: string; operationId: string } | undefined

  onScopeDispose(() => { generation++ })

  async function load(reset = false) {
    if (!enabled() || loading.value) return
    const request = generation
    const reading = ++listRequest
    loading.value = true
    loadFailed.value = false
    try {
      const page = await readPlaylists(reset ? null : cursor.value)
      if (request !== generation || reading !== listRequest) return
      if (reset) items.value = []
      const known = new Set(items.value.map(({ id }) => id))
      items.value.push(...page.items.filter(({ id }) => !known.has(id)))
      cursor.value = page.next_cursor
      cached.value = page.cached === true
    } catch (reason) {
      if (request !== generation || reading !== listRequest) return
      if (reset && reason === 'SERVER_UNREACHABLE') {
        items.value = items.value.filter((item) => !item.creation_status)
        cursor.value = null
      }
      loadFailed.value = true
      if (requiresProfileRefresh(reason)) onExpired()
    } finally {
      if (request === generation && reading === listRequest) loading.value = false
    }
  }

  async function create(title: string, description?: string): Promise<Playlist | false> {
    const label = title.trim()
    if (!enabled() || creating.value || !label) return false
    const request = generation
    const detail = description?.trim() || undefined
    if (pending?.title !== label || pending.description !== detail) {
      pending = { id: crypto.randomUUID(), title: label, description: detail, operationId: crypto.randomUUID() }
    }
    const { id, operationId } = pending
    creating.value = true
    createFailed.value = false
    try {
      const playlist = await createPlaylist({ id, title: label, ...(detail ? { description: detail } : {}) }, operationId, cached.value)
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
      return playlist
    } catch (reason) {
      if (request !== generation) return false
      createFailed.value = true
      if (requiresProfileRefresh(reason)) onExpired()
      return false
    } finally {
      if (request === generation) creating.value = false
    }
  }

  function update(playlist: Playlist) {
    items.value = items.value.map((item) => item.id === playlist.id ? playlist : item)
  }

  async function remove(playlist: Playlist, operationId: string, fromCache: boolean) {
    const request = generation
    const send = () => deletePlaylist(playlist.id, operationId, playlist.revision)
    try {
      await send()
    } catch (reason) {
      if (fromCache || !navigator.onLine || request !== generation
        || (reason !== 'SERVER_UNREACHABLE' && reason !== 'PLAYLIST_NOT_FOUND' && reason !== 'SYNC_CONFLICT')) throw reason
      await updateLibrary().catch((error: unknown) => { if (error !== 'OUTBOX_CONFLICT') throw error })
      if (request !== generation) return false
      await send()
    }
    if (request !== generation) return false
    listRequest++
    loading.value = false
    cursor.value = null
    items.value = items.value.filter(({ id }) => id !== playlist.id)
    cached.value = true
    void load(true)
    if (navigator.onLine) void updateLibrary().catch(() => undefined)
    return true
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

  return { items, cursor, cached, load, loading, loadFailed, create, creating, createFailed, update, remove }
}
