import type { CollectionCache } from '../../../shared/collections'
import type { Messages } from '../../../shared/i18n'
import type { Playlist, PlaylistItem } from '../../../shared/platform'
import type { PlaylistCollection } from './playlistCollection'
import { computed, onMounted, onScopeDispose, ref, watch } from 'vue'
import { isCollectionLimit, readLocalSnapshot, sameSnapshot } from '../../../shared/collections'
import { isSessionInvalidated, requiresProfileRefresh } from '../../../shared/platform'
import { extendPlaylistWindow, PLAYLIST_PAGE_SIZE, readPlaylistWindow } from './playlistCollection'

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
  const cursor = ref<string | null>(null)
  const pendingMoves = ref(false)
  const visibleCount = ref(PLAYLIST_PAGE_SIZE)
  const visibleItems = computed(() => items.value.slice(0, visibleCount.value))
  const hasMore = computed(() => visibleItems.value.length < items.value.length || cursor.value !== null)
  const complete = computed(() => playlist.value && cursor.value === null && items.value.length === playlist.value.item_count ? items.value : undefined)
  const loadingMore = ref(false)
  const completing = ref(false)
  let disposed = false
  let context = 0
  let activeRead: AbortController | undefined
  let activeTask: Promise<void> | undefined
  let completeTask: Promise<PlaylistItem[]> | undefined
  let loadedRevision = options.revision()
  let requestedPlaylistRevision = 0
  const visitedCursors = new Set<string>()

  function applyPage(page: PlaylistCollection) {
    const current = playlist.value
    if (current?.id === page.playlist.id && current.revision > page.playlist.revision) return
    if (!sameSnapshot(items.value, page.items)) items.value = page.items
    cached.value = page.cached === true
    cursor.value = page.next_cursor
    pendingMoves.value = Boolean(page.pending_moves)
    changesPending.value = Boolean(page.playlist.pending_removals || page.playlist.pending_insertions || page.pending_moves)
    version.value = page.playlist.revision
    playlist.value = page.playlist
    options.cache().set(options.id(), page)
    options.refreshed(page.playlist)
  }

  function beginRead() {
    const id = options.id()
    const owner = options.cache()
    const control = new AbortController()
    activeRead = control
    const active = () => !disposed && !control.signal.aborted && options.id() === id && options.cache() === owner
    const scope = { signal: control.signal, owner, revision: options.revision() }
    function finish() {
      if (activeRead === control) activeRead = undefined
    }
    return { id, owner, active, scope, finish }
  }

  function fail(reason: unknown, owner: CollectionCache<string, PlaylistCollection>, id: string, preferLocal = false) {
    if (reason === 'PLAYLIST_NOT_FOUND' || isSessionInvalidated(reason)) {
      owner.delete(id)
      playlist.value = undefined
      items.value = []
      cursor.value = null
    }
    if (!playlist.value || !preferLocal || reason === 'SYNC_CONFLICT') {
      error.value = isCollectionLimit(reason) ? 'collectionLimitReached' : reason === 'SYNC_CONFLICT' ? 'playlistChanged' : 'playlistLoadError'
    }
    if (requiresProfileRefresh(reason)) options.expired()
  }

  function load(preferLocal = false) {
    if (loading.value || refreshing.value || loadingMore.value || completing.value || disposed) return activeTask ?? Promise.resolve()
    const { id, owner, active, scope, finish } = beginRead()
    visitedCursors.clear()
    loading.value = !playlist.value
    refreshing.value = Boolean(playlist.value)
    error.value = undefined
    const wanted = visibleCount.value
    const task = (async () => {
      try {
        if (preferLocal) {
          checkingLocal.value = true
          const local = await readLocalSnapshot(() => readPlaylistWindow(id, wanted, active, true, scope), active)
          if (!active()) return
          checkingLocal.value = false
          if (local) {
            applyPage(local)
            loading.value = false
            if (!navigator.onLine) return
            refreshing.value = true
          }
        }
        const page = await readPlaylistWindow(id, wanted, active, false, scope)
        if (active()) applyPage(page)
      } catch (reason) {
        if (active()) fail(reason, owner, id, preferLocal)
      } finally {
        finish()
        if (active()) {
          checkingLocal.value = false
          loading.value = false
          refreshing.value = false
        }
      }
    })()
    activeTask = task
    void task.finally(() => { if (activeTask === task) activeTask = undefined })
    return task
  }

  function snapshot(): PlaylistCollection | undefined {
    return playlist.value ? { playlist: playlist.value, items: items.value, next_cursor: cursor.value, cached: cached.value, pending_moves: pendingMoves.value } : undefined
  }

  function loadMore() {
    if (disposed || !hasMore.value || loading.value || refreshing.value || loadingMore.value || completing.value || options.editing() || error.value) return
    const page = snapshot()
    if (!page) return
    const wanted = visibleCount.value + PLAYLIST_PAGE_SIZE
    if (page.items.length >= wanted || page.next_cursor === null) {
      visibleCount.value = wanted
      return
    }
    const { id, owner, active, scope, finish } = beginRead()
    loadingMore.value = true
    const task = (async () => {
      try {
        if (page.next_cursor !== null && visitedCursors.has(page.next_cursor)) throw new Error('Repeated playlist cursor')
        if (page.next_cursor !== null) visitedCursors.add(page.next_cursor)
        const next = await extendPlaylistWindow(page, wanted, active, scope)
        if (active()) {
          if (next.next_cursor !== null && visitedCursors.has(next.next_cursor)) throw new Error('Repeated playlist cursor')
          applyPage(next)
          visibleCount.value = wanted
        }
      } catch (reason) {
        if (active()) fail(reason, owner, id)
      } finally {
        finish()
        if (active()) loadingMore.value = false
      }
    })()
    activeTask = task
    void task.finally(() => { if (activeTask === task) activeTask = undefined })
    return task
  }

  function completeItems(): Promise<PlaylistItem[]> {
    if (completeTask) return completeTask
    if (complete.value) return Promise.resolve([...complete.value])
    const id = options.id()
    const owner = options.cache()
    const generation = context
    const current = () => !disposed && generation === context && id === options.id() && owner === options.cache()
    completing.value = true
    const task = (async () => {
      try {
        await activeTask
        if (!current()) throw new Error('Collection request cancelled')
        if (complete.value) return [...complete.value]
        const page = snapshot()
        if (!page || error.value) throw new Error('Incomplete playlist')
        const { active, scope, finish } = beginRead()
        try {
          const full = await extendPlaylistWindow(page, Infinity, active, scope)
          if (!active() || full.playlist.revision !== playlist.value?.revision) throw new Error('Collection request cancelled')
          applyPage(full)
          // The explicit action already fetched the entire verified snapshot.
          // No artificial twenty-row wait remains once every page is present.
          visibleCount.value = full.items.length
          return [...full.items]
        } catch (reason) {
          if (active()) fail(reason, owner, id)
          throw reason
        } finally {
          finish()
        }
      } finally {
        if (current()) completing.value = false
      }
    })()
    completeTask = task
    void task.then(() => { if (completeTask === task) completeTask = undefined }, () => { if (completeTask === task) completeTask = undefined })
    return task
  }

  function open() {
    const saved = options.cache().get(options.id())
    if (saved) applyPage(saved)
    void load(true)
  }

  onMounted(open)
  watch([options.id, options.cache], () => {
    context++
    activeRead?.abort()
    activeTask = undefined
    completeTask = undefined
    cursor.value = null
    pendingMoves.value = false
    visibleCount.value = PLAYLIST_PAGE_SIZE
    loadingMore.value = false
    completing.value = false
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
  watch([options.revision, loading, refreshing, loadingMore, completing, options.editing], ([revision, reading, updating, more, all, writing]) => {
    if (reading || updating || more || all || writing || loadedRevision === revision) return
    loadedRevision = revision
    if (playlist.value?.metadata_status) void load()
  })
  // Reload only when this particular playlist has newer published content.
  // Do not reload unrelated playlists on every library sync.
  watch([options.playlistRevision, loading, refreshing, loadingMore, completing, options.editing], ([revision, reading, updating, more, all, writing]) => {
    if (!reading && !updating && !more && !all && !writing && playlist.value && revision > playlist.value.revision && revision > requestedPlaylistRevision) {
      requestedPlaylistRevision = revision
      void load()
    }
  })
  // Continue with the next window only after publishing the current rows.
  // Yield a browser task between pages so rendering and user actions can run.
  // Explicit collection actions share activeTask and pause this continuation.
  watch([hasMore, visibleCount, loading, refreshing, loadingMore, completing, options.editing, error], (_, __, onCleanup) => {
    if (!hasMore.value || loading.value || refreshing.value || loadingMore.value || completing.value || options.editing() || error.value) return
    const timer = setTimeout(() => { void loadMore() }, 0)
    onCleanup(() => clearTimeout(timer))
  }, { flush: 'post' })
  onScopeDispose(() => { disposed = true; activeRead?.abort() })
  return { items, visibleItems, hasMore, complete, playlist, cached, changesPending, version, loading, checkingLocal, refreshing, loadingMore, completing, error, load, loadMore, completeItems }
}
