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
    if (loading.value) return
    const request = generation
    loading.value = true
    error.value = undefined
    try {
      const currentView = view.value
      const currentCursor = cursor.value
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
      items.value.push(...page.items)
      cursor.value = page.next_cursor
      cached.value = page.cached === true
      likesPending.value = page.likes_pending === true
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
    void load()
  }

  async function toggleLike(track: CatalogTrack) {
    if (!track.like || track.like.conflict || likeSaving.value) return
    const request = generation
    const attempt = ++likeAttempt
    let refresh = request
    const active = !track.like.active
    if (retryLike?.id !== track.id || retryLike.active !== active) {
      retryLike = { id: track.id, active, key: crypto.randomUUID() }
    }
    likeSaving.value = true
    likeError.value = undefined
    try {
      await setLiked(track.id, retryLike.key, active)
      retryLike = undefined
      if (request === generation) {
        if (view.value.kind === 'liked') {
          show(view.value)
          refresh = generation
        } else {
          track.like = { active, pending: true, conflict: false }
        }
      }
    } catch (reason) {
      if (request !== generation) return
      if (requiresProfileRefresh(reason)) onExpired()
      if (reason === 'OUTBOX_CONFLICT') track.like.conflict = true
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

  return { view, items, cursor, cached, loading, error, load, show, likesPending, likeSaving, likeError, toggleLike }
}
