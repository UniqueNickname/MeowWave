import type { Messages } from '../../../shared/i18n'
import type { CatalogEntry, CatalogTrack, CatalogView } from '../../../shared/platform'
import { onScopeDispose, ref } from 'vue'
import { readCatalogPage, requiresProfileRefresh, setLiked } from '../../../shared/platform'

export function useCatalog(onExpired: () => void, updateLibrary: () => Promise<void>) {
  const view = ref<CatalogView>({ kind: 'recent' })
  const items = ref<CatalogEntry[]>([])
  const cursor = ref<string | null>(null)
  const cached = ref(false)
  const loading = ref(false)
  const error = ref<keyof Messages>()
  const likeSaving = ref(false)
  const likesPending = ref(false)
  const likeError = ref<keyof Messages>()
  const knownLikes = ref<Record<string, NonNullable<CatalogTrack['like']>>>({})

  function likeState(track: CatalogTrack) {
    return knownLikes.value[track.id] ?? track.like
  }

  function rememberLike(track: CatalogTrack, state: NonNullable<CatalogTrack['like']>) {
    knownLikes.value[track.id] = state
    track.like = state
    for (const entry of items.value) {
      if (entry.kind === 'recording' && entry.recording.id === track.id) entry.recording.like = state
    }
  }
  let generation = 0
  let likeAttempt = 0
  let disposed = false
  let flushLikes = Promise.resolve()
  let retryLike: { id: string; active: boolean; key: string } | undefined

  onScopeDispose(() => {
    generation++
    disposed = true
  })

  async function load() {
    if (loading.value || view.value.kind === 'discovery') return
    const request = generation
    loading.value = true
    error.value = undefined
    try {
      const currentView = view.value
      let currentCursor = cursor.value
      const seen = new Set<string>()
      do {
        if (currentCursor) {
          if (seen.has(currentCursor)) throw new Error('Repeated artist cursor')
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
        for (const entry of page.items) {
          if (entry.kind === 'recording' && entry.recording.like) knownLikes.value[entry.recording.id] = entry.recording.like
        }
        items.value.push(...page.items)
        cursor.value = page.next_cursor
        cached.value = page.cached === true
        likesPending.value = page.likes_pending === true
        currentCursor = page.next_cursor
      } while (currentView.kind === 'artist' && currentCursor && request === generation)
    } catch (reason) {
      if (request !== generation) return
      if (reason === 'SYNC_CONFLICT' && cached.value && cursor.value) {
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

  function show(next: CatalogView) {
    generation++
    view.value = next
    items.value = []
    cursor.value = null
    cached.value = false
    likesPending.value = false
    loading.value = false
    likeError.value = undefined
    error.value = undefined
    if (next.kind !== 'discovery') void load()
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

  return { view, items, cursor, cached, loading, error, load, show, likesPending, likeSaving, likeError, likeState, toggleLike }
}
