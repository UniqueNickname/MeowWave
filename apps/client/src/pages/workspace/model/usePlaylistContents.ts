import type { CollectionCache } from '../../../shared/collections'
import type { Messages } from '../../../shared/i18n'
import type { Playlist, PlaylistItem } from '../../../shared/platform'
import type { PlaylistCollection } from './playlistCollection'
import { onMounted, onScopeDispose, ref, watch } from 'vue'
import { isCollectionLimit, readLocalSnapshot, sameSnapshot } from '../../../shared/collections'
import { isSessionInvalidated, requiresProfileRefresh } from '../../../shared/platform'
import { readPlaylistCollection } from './playlistCollection'

interface Options {
  id: () => string
  cache: () => CollectionCache<string, PlaylistCollection>
  revision: () => number
  playlistRevision: () => number
  editing: () => boolean
  refreshed: (playlist: Playlist) => void
  expired: () => void
}

export function usePlaylistContents(options: Options) {
  const items = ref<PlaylistItem[]>([])
  const playlist = ref<Playlist>()
  const cached = ref(false)
  const changesPending = ref(false)
  const version = ref<number | null>(null)
  const loading = ref(false)
  const checkingLocal = ref(false)
  const refreshing = ref(false)
  const error = ref<keyof Messages>()
  let disposed = false
  let activeRead: AbortController | undefined
  let loadedRevision = options.revision()
  let requestedPlaylistRevision = 0

  function applyPage(page: PlaylistCollection) {
    const current = playlist.value
    if (current?.id === page.playlist.id && current.revision > page.playlist.revision) return
    if (!sameSnapshot(items.value, page.items)) items.value = page.items
    cached.value = page.cached === true
    changesPending.value = Boolean(page.playlist.pending_removals || page.playlist.pending_insertions || page.pending_moves)
    version.value = page.playlist.revision
    playlist.value = page.playlist
    options.cache().set(options.id(), page)
    options.refreshed(page.playlist)
  }

  async function load(preferLocal = false) {
    if (loading.value || refreshing.value || disposed) return
    const id = options.id()
    const owner = options.cache()
    const control = new AbortController()
    activeRead = control
    const active = () => !disposed && !control.signal.aborted && options.id() === id && options.cache() === owner
    const scope = { signal: control.signal, owner, revision: options.revision() }
    loading.value = !playlist.value
    refreshing.value = Boolean(playlist.value)
    error.value = undefined
    try {
      if (preferLocal) {
        checkingLocal.value = true
        const local = await readLocalSnapshot(() => readPlaylistCollection(id, active, true, scope), active)
        if (!active()) return
        checkingLocal.value = false
        if (local) {
          applyPage(local)
          loading.value = false
          if (!navigator.onLine) return
          refreshing.value = true
        }
      }
      const page = await readPlaylistCollection(id, active, false, scope)
      if (active()) applyPage(page)
    } catch (reason) {
      if (!active()) return
      if (reason === 'PLAYLIST_NOT_FOUND' || isSessionInvalidated(reason)) {
        owner.delete(id)
        playlist.value = undefined
        items.value = []
      }
      if (!playlist.value || !preferLocal || reason === 'SYNC_CONFLICT') {
        error.value = isCollectionLimit(reason) ? 'collectionLimitReached' : reason === 'SYNC_CONFLICT' ? 'playlistChanged' : 'playlistLoadError'
      }
      if (requiresProfileRefresh(reason)) options.expired()
    } finally {
      if (activeRead === control) activeRead = undefined
      if (active()) {
        checkingLocal.value = false
        loading.value = false
        refreshing.value = false
      }
    }
  }

  function open() {
    const saved = options.cache().get(options.id())
    if (saved) applyPage(saved)
    void load(true)
  }

  onMounted(open)
  watch([options.id, options.cache], () => {
    activeRead?.abort()
    playlist.value = undefined
    items.value = []
    version.value = null
    requestedPlaylistRevision = 0
    cached.value = false
    changesPending.value = false
    loading.value = false
    checkingLocal.value = false
    refreshing.value = false
    open()
  }, { flush: 'sync' })
  watch([options.revision, loading, refreshing, options.editing], ([revision, reading, updating, writing]) => {
    if (reading || updating || writing || loadedRevision === revision) return
    loadedRevision = revision
    if (playlist.value?.metadata_status) void load()
  })
  // Reload only when this particular playlist has newer published content.
  // Do not reload unrelated playlists on every library sync.
  watch([options.playlistRevision, loading, refreshing, options.editing], ([revision, reading, updating, writing]) => {
    if (!reading && !updating && !writing && playlist.value && revision > playlist.value.revision && revision > requestedPlaylistRevision) {
      requestedPlaylistRevision = revision
      void load()
    }
  })
  onScopeDispose(() => { disposed = true; activeRead?.abort() })
  return { items, playlist, cached, changesPending, version, loading, checkingLocal, refreshing, error, load }
}
