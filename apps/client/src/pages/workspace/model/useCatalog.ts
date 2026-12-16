import type { Messages } from '../../../shared/i18n'
import type { CatalogDestination, CatalogEntry, CatalogTrack, CatalogView, DiscoveryDestination } from '../../../shared/platform'
import { onScopeDispose, ref } from 'vue'
import { isSessionInvalidated, readCatalogPage, requiresProfileRefresh, setLiked } from '../../../shared/platform'
import { useTrackLikes } from './useTrackLikes'

export function useCatalog(onExpired: () => void, updateLibrary: () => Promise<void>, libraryRevision: () => number = () => 0) {
  const view = ref<CatalogView>({ kind: 'recent' })
  const items = ref<CatalogEntry[]>([])
  const cursor = ref<string | null>(null)
  const cached = ref(false)
  const loading = ref(false)
  const checkingLocal = ref(false)
  const refreshing = ref(false)
  const error = ref<keyof Messages>()
  const likeSaving = ref(false)
  const likesPending = ref(false)
  const likeError = ref<keyof Messages>()
  const likes = useTrackLikes(libraryRevision)
  const likeState = likes.read

  function rememberLike(track: CatalogTrack, state: NonNullable<CatalogTrack['like']>) {
    likes.changed(track, state)
    track.like = state
    for (const entry of items.value) {
      if (entry.kind === 'recording' && entry.recording.id === track.id) entry.recording.like = state
    }
  }
  interface Snapshot { items: CatalogEntry[]; cursor: string | null; cached: boolean; likesPending: boolean; releaseView?: CatalogDestination }
  const snapshots = new Map<string, Snapshot>()
  const discoveryArtwork = new Map<string, string>()
  const viewKey = (target: CatalogView) => target.kind === 'search'
    ? JSON.stringify([target.kind, target.query, target.filter])
    : 'id' in target ? JSON.stringify([target.kind, target.id, 'scope' in target ? target.scope : null]) : target.kind
  const fullCollection = (target: CatalogView) => ['artist', 'release', 'liked'].includes(target.kind)
  const canCache = (target: CatalogView) => target.kind !== 'recent' && target.kind !== 'discovery'
  let generation = 0
  let likeAttempt = 0
  let disposed = false
  let flushLikes = Promise.resolve()
  let retryLike: { id: string; active: boolean; key: string } | undefined

  onScopeDispose(() => {
    generation++
    disposed = true
  })

  function applyRelease(release?: Extract<CatalogEntry, { kind: 'release' }>['release']) {
    const current = view.value
    if (current.kind !== 'release' || release?.id !== current.id) return
    view.value = {
      ...current,
      groupId: release.type === 'album' ? release.group_id ?? current.groupId : current.groupId,
      artist: release.artists.map(artist => artist.name).join(', ') || current.artist,
      artistCredits: release.artists.length ? release.artists : current.artistCredits,
      year: release.release_date?.slice(0, 4) ?? current.year,
    }
  }

  async function load() {
    if (loading.value || refreshing.value || view.value.kind === 'discovery') return
    const request = generation
    loading.value = true
    error.value = undefined
    try {
      const currentView = view.value
      if (currentView.kind === 'release' && !cursor.value && !items.value.length) {
        checkingLocal.value = true
        try {
          const local: CatalogEntry[] = []
          const seen = new Set<string>()
          let next: string | null = null
          do {
            const page = await readCatalogPage(currentView, next, true)
            if (request !== generation) return
            if (!page.cached) throw new Error('Expected local catalog page')
            applyRelease(page.release)
            local.push(...page.items)
            next = page.next_cursor
            if (next && seen.has(next)) throw new Error('Repeated collection cursor')
            if (next) seen.add(next)
          } while (next)
          if (local.length) {
            for (const entry of local) {
              if (entry.kind === 'recording' && entry.recording.like) likes.remember(entry.recording, entry.recording.like)
            }
            items.value = local
            cached.value = true
            loading.value = false
            checkingLocal.value = false
            void refresh()
            return
          }
        } catch {
          // A missing or inconsistent snapshot is not a failed online load.
        } finally {
          if (request === generation) checkingLocal.value = false
        }
        if (request !== generation) return
      }
      let currentCursor = cursor.value
      const collected: CatalogEntry[] = []
      const seen = new Set<string>()
      do {
        if (currentCursor) {
          if (seen.has(currentCursor)) throw new Error('Repeated collection cursor')
          seen.add(currentCursor)
        }
        const page = await readCatalogPage(currentView, currentCursor).catch(async (reason: unknown) => {
          if (request !== generation || (currentView.kind !== 'liked' && currentView.kind !== 'saved_albums') || currentCursor || reason !== 'SERVER_UNREACHABLE') throw reason
          try {
            await updateLibrary()
          } catch (error) {
            if (error !== 'OUTBOX_CONFLICT') throw error
          }
          if (request !== generation) throw reason
          return readCatalogPage(currentView, null)
        })
        if (request !== generation) return
        applyRelease(page.release)
        for (const entry of page.items) {
          if (entry.kind === 'recording' && entry.recording.like) likes.remember(entry.recording, entry.recording.like)
        }
        if (fullCollection(currentView)) collected.push(...page.items)
        else items.value.push(...page.items)
        if (!fullCollection(currentView)) cursor.value = page.next_cursor
        cached.value = page.cached === true
        likesPending.value = page.likes_pending === true
        currentCursor = page.next_cursor
      } while (fullCollection(currentView) && currentCursor)
      if (fullCollection(currentView)) {
        items.value = collected
        cursor.value = null
      }
    } catch (reason) {
      if (request !== generation) return
      if (reason === 'SYNC_CONFLICT' && cached.value && (cursor.value || fullCollection(view.value))) {
        show(view.value)
      } else if (requiresProfileRefresh(reason)) {
        error.value = 'authExpired'
        onExpired()
      } else {
        error.value = reason === 'VALIDATION_FAILED' && view.value.kind === 'search'
          ? 'catalogInvalidQuery'
          : view.value.kind === 'liked' ? 'likedTracksUnavailable' : 'catalogUnavailable'
      }
    } finally {
      if (request === generation) loading.value = false
    }
  }

  function cacheDiscoveryArtwork(destination: DiscoveryDestination, artwork: string) {
    const key = viewKey(destination)
    discoveryArtwork.delete(key)
    discoveryArtwork.set(key, artwork)
    while (discoveryArtwork.size > 12) discoveryArtwork.delete(discoveryArtwork.keys().next().value!)
  }

  function rememberDiscoveryArtwork(destination: DiscoveryDestination, artwork: string) {
    const current = view.value
    if (current.kind !== 'discovery' || viewKey(current) !== viewKey(destination) || !artwork) return
    if (current.artwork?.startsWith('data:image/') && !artwork.startsWith('data:image/')) return
    cacheDiscoveryArtwork(current, artwork)
    if (current.artwork !== artwork) view.value = { ...current, artwork }
  }

  function show(next: CatalogView) {
    generation++
    if (next.kind === 'discovery') {
      const previous = discoveryArtwork.get(viewKey(next))
      const artwork = previous?.startsWith('data:image/') && !next.artwork?.startsWith('data:image/')
        ? previous : next.artwork || previous
      if (artwork) cacheDiscoveryArtwork(next, artwork)
      view.value = artwork ? { ...next, artwork } : next
    } else {
      view.value = next
    }
    items.value = []
    cursor.value = null
    cached.value = false
    likesPending.value = false
    loading.value = false
    checkingLocal.value = false
    refreshing.value = false
    likeError.value = undefined
    error.value = undefined
    if (next.kind !== 'discovery') void load()
  }

  // Periodic sync must not clear the visible list or reset its pagination.
  async function refresh() {
    if (loading.value || refreshing.value || view.value.kind === 'discovery') return
    const request = generation
    refreshing.value = true
    const target = view.value
    const wanted = items.value.length
    const updated: CatalogEntry[] = []
    const seen = new Set<string>()
    let next: string | null = null
    try {
      do {
        const page = await readCatalogPage(target, next)
        if (request !== generation || loading.value) return
        applyRelease(page.release)
        updated.push(...page.items)
        next = page.next_cursor
        if (next && seen.has(next)) return
        if (next) seen.add(next)
        if (!next || (!fullCollection(target) && updated.length >= wanted)) {
          for (const entry of updated) {
            if (entry.kind === 'recording' && entry.recording.like) likes.remember(entry.recording, entry.recording.like)
          }
          if (target.kind === 'release' && page.cached && !updated.length && items.value.length) return
          if (JSON.stringify(items.value) !== JSON.stringify(updated)) items.value = updated
          cursor.value = next
          cached.value = page.cached === true
          likesPending.value = page.likes_pending === true
          return
        }
      } while (next)
    } catch (reason) {
      // Preserve the last visible page on transient sync/network errors.
      if (request === generation && requiresProfileRefresh(reason)) {
        if (isSessionInvalidated(reason)) {
          snapshots.clear()
          items.value = []
          cursor.value = null
          error.value = 'authExpired'
        }
        onExpired()
      }
    } finally {
      if (request === generation) refreshing.value = false
    }
  }

  function navigate(next: CatalogView, restore: boolean) {
    if (canCache(view.value) && !loading.value && !error.value) {
      const key = viewKey(view.value)
      snapshots.delete(key)
      snapshots.set(key, {
        items: [...items.value], cursor: cursor.value, cached: cached.value, likesPending: likesPending.value,
        releaseView: view.value.kind === 'release' ? view.value : undefined,
      })
      while (snapshots.size > 12) snapshots.delete(snapshots.keys().next().value!)
    }
    const saved = restore || fullCollection(next) ? snapshots.get(viewKey(next)) : undefined
    if (!saved) {
      show(next)
      return
    }
    generation++
    view.value = next.kind === 'release' && !next.groupId ? saved.releaseView ?? next : next
    items.value = [...saved.items]
    cursor.value = saved.cursor
    cached.value = saved.cached
    likesPending.value = saved.likesPending
    loading.value = false
    checkingLocal.value = false
    refreshing.value = false
    error.value = undefined
    likeError.value = undefined
    if (!restore || next.kind === 'release') void refresh()
  }

  function invalidateHistory() {
    snapshots.clear()
  }

  async function toggleLike(track: CatalogTrack) {
    const state = likeState(track)
    if (!state || state.conflict || likeSaving.value) return
    const request = generation
    const attempt = ++likeAttempt
    let refresh = request
    const active = !state.active
    if (retryLike?.id !== track.id || retryLike.active !== active) {
      retryLike = { id: track.id, active, key: crypto.randomUUID() }
    }
    likeSaving.value = true
    likeError.value = undefined
    try {
      await setLiked(track.id, retryLike.key, active)
      retryLike = undefined
      if (disposed) return
      invalidateHistory()
      rememberLike(track, { active, pending: true, conflict: false })
      if (view.value.kind === 'liked') {
        show(view.value)
        refresh = generation
      }
    } catch (reason) {
      if (disposed) return
      if (requiresProfileRefresh(reason)) onExpired()
      if (reason === 'OUTBOX_CONFLICT') rememberLike(track, { ...state, conflict: true })
      likeError.value = reason === 'OUTBOX_CONFLICT' ? 'likeNeedsReview' : 'likeSaveFailed'
      return
    } finally {
      likeSaving.value = false
    }
    if (navigator.onLine) {
      flushLikes = flushLikes.then(() => disposed ? undefined : updateLibrary()).catch((reason: unknown) => {
        if (reason !== 'OUTBOX_CONFLICT') throw reason
      }).then(() => {
        if (refresh === generation && attempt === likeAttempt) show(view.value)
      }).catch(() => {})
    }
  }

  return { view, items, cursor, cached, loading, checkingLocal, refreshing, error, load, show, refresh, navigate, invalidateHistory, rememberDiscoveryArtwork, likesPending, likeSaving, likeError, likeState, toggleLike }
}
