import type { Messages } from '../../../shared/i18n'
import type { CatalogDestination, CatalogEntry, CatalogSearchEntry, CatalogTrack, CatalogView, DiscoveryDestination, LocalCatalogDestination, LocalCatalogHit, SnapshotStatus } from '../../../shared/platform'
import { onScopeDispose, ref, watch } from 'vue'
import { useTrackLikes } from '../../../entities/playback-queue'
import { CollectionCache, collectionReadKey, collectionReads, collectionWeight, createRequestScope, enforceCollectionSize, isCollectionLimit, readLocalSnapshot, sameSnapshot, walkPages } from '../../../shared/collections'
import { deviceCatalogRevision, isSessionInvalidated, readCatalogPage, readCatalogSearchPage, readLocalCatalogEntity, requiresProfileRefresh, setLiked } from '../../../shared/platform'

function deviceEntryKey(entry: CatalogSearchEntry): string {
  switch (entry.kind) {
    case 'recording': return `recording:${entry.recording.id}`
    case 'artist': return `artist:${entry.artist.id}`
    case 'release': return `release:${entry.release.id}`
    case 'catalog_only': return `seed:${entry.entry.entity}:${entry.entry.external_id}`
  }
}

export function useCatalog(onExpired: () => void, updateLibrary: () => Promise<void>, libraryRevision: () => number = () => 0, profile: () => string = () => '') {
  const view = ref<CatalogView>({ kind: 'recent' })
  const items = ref<CatalogSearchEntry[]>([])
  const cursor = ref<string | null>(null)
  const cached = ref(false)
  const loading = ref(false)
  const checkingLocal = ref(false)
  const deviceSnapshot = ref(false)
  const snapshotStatus = ref<SnapshotStatus>()
  const suggestedQuery = ref<string>()
  const refreshing = ref(false)
  const error = ref<keyof Messages>()
  const likeSaving = ref(false)
  const likesPending = ref(false)
  const likeError = ref<keyof Messages>()
  const likes = useTrackLikes(libraryRevision, profile)
  const likeState = likes.read

  function rememberLike(track: CatalogTrack, state: NonNullable<CatalogTrack['like']>) {
    likes.changed(track, state)
    track.like = state
    for (const entry of items.value) {
      if (entry.kind === 'recording' && entry.recording.id === track.id) entry.recording.like = state
    }
  }
  interface Snapshot { items: CatalogSearchEntry[]; cursor: string | null; cached: boolean; likesPending: boolean; deviceSnapshot: boolean; snapshotStatus?: SnapshotStatus; suggestedQuery?: string; releaseView?: CatalogDestination; localEntityView?: LocalCatalogDestination }
  const snapshots = new CollectionCache<string, Snapshot>(value => collectionWeight(value, value.items.length))
  const discoveryArtwork = new CollectionCache<string, string>(value => ({ items: 1, bytes: value.length * 2 }), { entries: 12, items: 12, bytes: 4 * 1024 * 1024 })
  const viewKey = (target: CatalogView) => target.kind === 'search'
    ? JSON.stringify([target.kind, target.query, target.filter])
    : 'id' in target ? JSON.stringify([target.kind, target.id, 'scope' in target ? target.scope : null]) : target.kind
  const fullCollection = (target: CatalogView) => ['artist', 'release', 'liked'].includes(target.kind)
  const canCache = (target: CatalogView) => target.kind !== 'recent' && target.kind !== 'discovery'
  const scope = createRequestScope()
  let likeAttempt = 0
  let disposed = false
  let flushLikes = Promise.resolve()
  let retryLike: { id: string; active: boolean; key: string } | undefined

  onScopeDispose(() => {
    scope.invalidate()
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

  function applyLocalEntity(entity?: LocalCatalogHit) {
    const current = view.value
    if (current.kind !== 'local_entity' || !entity || entity.entity !== current.scope || entity.external_id !== current.id) return
    view.value = { ...current, display: entity, title: entity.title, year: entity.year?.toString() }
  }

  function readPage(target: Exclude<CatalogView, DiscoveryDestination>, next: string | null, signal: AbortSignal, localOnly = false, retry = false) {
    return collectionReads.read(
      native => target.kind === 'search' ? readCatalogSearchPage(target, next, localOnly, native)
        : target.kind === 'local_entity' ? readLocalCatalogEntity(target, next, localOnly, native)
          : readCatalogPage(target, next, localOnly, native),
      { signal, key: collectionReadKey(snapshots, profile(), libraryRevision(), viewKey(target), next, localOnly, retry) },
    )
  }

  async function load() {
    if (loading.value || refreshing.value || view.value.kind === 'discovery') return
    const request = scope.current()
    loading.value = true
    error.value = undefined
    try {
      const currentView = view.value
      if ((currentView.kind === 'search' || currentView.kind === 'local_entity') && !cursor.value && !items.value.length) {
        checkingLocal.value = true
        const local = await readLocalSnapshot(
          () => readPage(currentView, null, scope.signal(request), true),
          () => scope.active(request),
        )
        if (!scope.active(request)) return
        checkingLocal.value = false
        if (local?.cached && (local.items.length || local.catalog_entity || !navigator.onLine)) {
          for (const entry of local.items) {
            if (entry.kind === 'recording' && entry.recording.like) likes.remember(entry.recording, entry.recording.like)
          }
          applyLocalEntity(local.catalog_entity)
          items.value = local.items
          cursor.value = local.next_cursor
          cached.value = true
          deviceSnapshot.value = local.device_snapshot === true
          snapshotStatus.value = local.snapshot_status
          suggestedQuery.value = local.suggested_query
          loading.value = false
          if (navigator.onLine && !deviceSnapshot.value) void refresh()
          return
        }
      }
      if (currentView.kind === 'release' && !cursor.value && !items.value.length) {
        checkingLocal.value = true
        const local = await readLocalSnapshot(async () => {
          const entries: CatalogSearchEntry[] = []
          let release: Awaited<ReturnType<typeof readCatalogSearchPage>>['release']
          await walkPages<string | null>(null, async (next, signal) => {
            const page = await readPage(currentView, next, signal, true)
            if (!page.cached) throw new Error('Expected local catalog page')
            enforceCollectionSize(entries.length + page.items.length)
            entries.push(...page.items)
            release = page.release ?? release
            return page.next_cursor
          }, { active: () => scope.active(request), signal: scope.signal(request) })
          return { entries, release }
        }, () => scope.active(request))
        if (!scope.active(request)) return
        checkingLocal.value = false
        if (local?.entries.length) {
          applyRelease(local.release)
          for (const entry of local.entries) {
            if (entry.kind === 'recording' && entry.recording.like) likes.remember(entry.recording, entry.recording.like)
          }
          items.value = local.entries
          cached.value = true
          loading.value = false
          if (navigator.onLine) void refresh()
          return
        }
      }
      const collected: CatalogSearchEntry[] = []
      let last: Awaited<ReturnType<typeof readCatalogSearchPage>> | undefined
      let release: Awaited<ReturnType<typeof readCatalogSearchPage>>['release']
      const full = fullCollection(currentView)
      await walkPages<string | null>(cursor.value, async (currentCursor, signal) => {
        const page = await readPage(currentView, currentCursor, signal, deviceSnapshot.value || (currentView.kind === 'local_entity' && !navigator.onLine)).catch(async (reason: unknown) => {
          if (!scope.active(request) || currentView.kind !== 'liked' || currentCursor || reason !== 'SERVER_UNREACHABLE') throw reason
          try {
            await updateLibrary()
          } catch (error) {
            if (error !== 'OUTBOX_CONFLICT') throw error
          }
          if (!scope.active(request)) throw reason
          return readPage(currentView, null, signal, false, true)
        })
        if (currentCursor !== null && page.next_cursor === currentCursor) throw new Error('Repeated collection cursor')
        if (full && last && Boolean(page.cached) !== Boolean(last.cached)) throw new Error('Collection source changed')
        enforceCollectionSize((full ? 0 : items.value.length) + collected.length + page.items.length)
        if (page.device_snapshot && cursor.value) {
          const keys = new Set(items.value.map(deviceEntryKey))
          collected.push(...page.items.filter(entry => !keys.has(deviceEntryKey(entry))))
        } else {
          collected.push(...page.items)
        }
        release = page.release ?? release
        last = page
        return full ? page.next_cursor : null
      }, { active: () => scope.active(request), signal: scope.signal(request) })
      if (!scope.active(request) || !last) return
      const page: Awaited<ReturnType<typeof readCatalogSearchPage>> = last
      applyRelease(release)
      applyLocalEntity(page.catalog_entity)
      for (const entry of collected) {
        if (entry.kind === 'recording' && entry.recording.like) likes.remember(entry.recording, entry.recording.like)
      }
      items.value = full ? collected : [...items.value, ...collected]
      cursor.value = full ? null : page.next_cursor
      cached.value = page.cached === true
      snapshotStatus.value = page.snapshot_status
      suggestedQuery.value = page.suggested_query
      deviceSnapshot.value = page.device_snapshot === true
      likesPending.value = page.likes_pending === true
    } catch (reason) {
      if (!scope.active(request)) return
      if ((reason === 'CURSOR_EXPIRED' && cursor.value) || (reason === 'SYNC_CONFLICT' && cached.value && (cursor.value || fullCollection(view.value)))) {
        show(view.value)
      } else if (requiresProfileRefresh(reason)) {
        error.value = 'authExpired'
        onExpired()
      } else {
        error.value = isCollectionLimit(reason) ? 'collectionLimitReached' : reason === 'VALIDATION_FAILED' && view.value.kind === 'search'
          ? 'catalogInvalidQuery'
          : view.value.kind === 'liked' ? 'likedTracksUnavailable' : 'catalogUnavailable'
      }
    } finally {
      if (scope.active(request)) loading.value = false
    }
  }

  function cacheDiscoveryArtwork(destination: DiscoveryDestination, artwork: string) {
    const key = viewKey(destination)
    discoveryArtwork.set(key, artwork)
  }

  function rememberDiscoveryArtwork(destination: DiscoveryDestination, artwork: string) {
    const current = view.value
    if (current.kind !== 'discovery' || viewKey(current) !== viewKey(destination) || !artwork) return
    if (current.artwork?.startsWith('data:image/') && !artwork.startsWith('data:image/')) return
    cacheDiscoveryArtwork(current, artwork)
    if (current.scope === 'artist') {
      if (current.artwork !== artwork || !current.artworkResolved) view.value = { ...current, artwork, artworkResolved: true }
    } else if (current.artwork !== artwork) {
      view.value = { ...current, artwork }
    }
  }

  function show(next: CatalogView) {
    scope.invalidate()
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
    snapshotStatus.value = undefined
    suggestedQuery.value = undefined
    deviceSnapshot.value = false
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
    const request = scope.current()
    refreshing.value = true
    const target = view.value
    if (target.kind === 'local_entity' && !navigator.onLine && !deviceSnapshot.value) { refreshing.value = false; return }
    const wanted = items.value.length
    const updated: CatalogSearchEntry[] = []
    let last: Awaited<ReturnType<typeof readCatalogSearchPage>> | undefined
    let release: Awaited<ReturnType<typeof readCatalogSearchPage>>['release']
    try {
      await walkPages<string | null>(null, async (next, signal) => {
        const page = await readPage(target, next, signal, deviceSnapshot.value)
        if (next !== null && page.next_cursor === next) throw new Error('Repeated collection cursor')
        if (fullCollection(target) && last && Boolean(page.cached) !== Boolean(last.cached)) throw new Error('Collection source changed')
        enforceCollectionSize(updated.length + page.items.length)
        updated.push(...page.items)
        release = page.release ?? release
        last = page
        return !fullCollection(target) && updated.length >= wanted ? null : page.next_cursor
      }, { active: () => scope.active(request) && !loading.value, signal: scope.signal(request) })
      if (!scope.active(request) || !last) return
      const page: Awaited<ReturnType<typeof readCatalogSearchPage>> = last
      if (target.kind === 'release' && page.cached && !updated.length && items.value.length) return
      applyRelease(release)
      applyLocalEntity(page.catalog_entity)
      for (const entry of updated) {
        if (entry.kind === 'recording' && entry.recording.like) likes.remember(entry.recording, entry.recording.like)
      }
      if (!sameSnapshot(items.value, updated)) items.value = updated
      cursor.value = page.next_cursor
      cached.value = page.cached === true
      snapshotStatus.value = page.snapshot_status
      suggestedQuery.value = page.suggested_query
      deviceSnapshot.value = page.device_snapshot === true
      likesPending.value = page.likes_pending === true
    } catch (reason) {
      // Preserve the last visible page on transient sync/network errors.
      if (scope.active(request) && requiresProfileRefresh(reason)) {
        if (isSessionInvalidated(reason)) {
          snapshots.clear()
          items.value = []
          cursor.value = null
          error.value = 'authExpired'
        }
        onExpired()
      }
    } finally {
      if (scope.active(request)) refreshing.value = false
    }
  }

  function navigate(next: CatalogView, restore: boolean) {
    if (canCache(view.value) && !loading.value && !error.value) {
      const key = viewKey(view.value)
      snapshots.set(key, {
        items: [...items.value], cursor: cursor.value, cached: cached.value, likesPending: likesPending.value, deviceSnapshot: deviceSnapshot.value, snapshotStatus: snapshotStatus.value, suggestedQuery: suggestedQuery.value,
        releaseView: view.value.kind === 'release' ? view.value : undefined,
        localEntityView: view.value.kind === 'local_entity' ? view.value : undefined,
      })
    }
    const saved = restore || fullCollection(next) ? snapshots.get(viewKey(next)) : undefined
    if (!saved) {
      show(next)
      return
    }
    scope.invalidate()
    view.value = next.kind === 'release' && !next.groupId ? saved.releaseView ?? next : next.kind === 'local_entity' ? saved.localEntityView ?? next : next
    items.value = [...saved.items]
    cursor.value = saved.cursor
    cached.value = saved.cached
    snapshotStatus.value = saved.snapshotStatus
    suggestedQuery.value = saved.suggestedQuery
    deviceSnapshot.value = saved.deviceSnapshot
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
    const request = scope.current()
    const owner = profile()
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
      if (disposed || profile() !== owner || attempt !== likeAttempt) return
      retryLike = undefined
      invalidateHistory()
      rememberLike(track, { active, pending: true, conflict: false })
      if (view.value.kind === 'liked') {
        show(view.value)
        refresh = scope.current()
      }
    } catch (reason) {
      if (disposed || profile() !== owner || attempt !== likeAttempt) return
      if (requiresProfileRefresh(reason)) onExpired()
      if (reason === 'OUTBOX_CONFLICT') rememberLike(track, { ...state, conflict: true })
      likeError.value = reason === 'OUTBOX_CONFLICT' ? 'likeNeedsReview' : 'likeSaveFailed'
      return
    } finally {
      if (profile() === owner && attempt === likeAttempt) likeSaving.value = false
    }
    if (navigator.onLine) {
      flushLikes = flushLikes.then(() => disposed || profile() !== owner || attempt !== likeAttempt ? undefined : updateLibrary()).catch((reason: unknown) => {
        if (reason !== 'OUTBOX_CONFLICT') throw reason
      }).then(() => {
        if (scope.active(refresh) && attempt === likeAttempt) show(view.value)
      }).catch(() => {})
    }
  }

  watch(deviceCatalogRevision, () => {
    snapshots.clear()
    if (view.value.kind === 'search' || view.value.kind === 'local_entity') show(view.value)
  })

  watch(profile, () => {
    snapshots.clear()
    discoveryArtwork.clear()
    likeAttempt++
    retryLike = undefined
    likeSaving.value = false
    const current = view.value
    show(current.kind === 'discovery' ? { ...current, artwork: undefined } : current)
  }, { flush: 'sync' })

  return { view, items, cursor, cached, deviceSnapshot, snapshotStatus, suggestedQuery, loading, checkingLocal, refreshing, error, load, show, refresh, navigate, invalidateHistory, rememberDiscoveryArtwork, likesPending, likeSaving, likeError, likeState, toggleLike, trackLikes: likes }
}
