import type { Ref } from 'vue'
import type { RouteLocationNormalizedLoaded, RouteLocationRaw, Router } from 'vue-router'
import type { CatalogDestination, CatalogView } from '../../../shared/platform'
import type { AlbumEditorTarget } from './useAlbumEditor'
import type { RecordingEditorTarget } from './useRecordingEditor'
import { computed, inject, provide, shallowRef, watch } from 'vue'
import { draftTitle } from '../../../shared/platform/local-audio-draft'
import { catalogLocation } from './workspaceRouter'

type Entry =
  | { kind: 'artist'; key: string; id?: string; initialName?: string }
  | { kind: 'album'; key: string; target: AlbumEditorTarget }
  | { kind: 'recording'; key: string; target: RecordingEditorTarget }
type Parent = Exclude<Entry, { kind: 'artist' }>
const key = Symbol('catalogEditor')
type Nav = ReturnType<typeof useCatalogEditorNavigation>

export function useCatalogEditorNavigation(router: Router, route: RouteLocationNormalizedLoaded, view: Ref<CatalogView>, refresh: () => Promise<void>, notifySaved: () => void, profile: () => string) {
  let origin: { path: string; album?: CatalogDestination } | undefined
  const parent = shallowRef<Parent>()
  const entry = computed<Entry | undefined>(() => {
    const id = typeof route.params.id === 'string' ? route.params.id : undefined
    const key = route.path
    const state = router.options.history.state
    const ownDraft = state.localAudioDraftProfile === profile()
    const initialTitle = ownDraft ? draftTitle(state.localAudioDraftTitle) : ''
    switch (route.name) {
      case 'artist-create': return { kind: 'artist', key, initialName: initialTitle }
      case 'artist-edit': return { kind: 'artist', key, id }
      case 'album-create': return { kind: 'album', key, target: { initialTitle } }
      case 'album-edit': return { kind: 'album', key, target: { id } }
      case 'album-edition': return { kind: 'album', key, target: { id, newEdition: true } }
      case 'recording-edit': return { kind: 'recording', key, target: { id } }
      case 'recording-create': {
        const releaseId = typeof route.params.albumId === 'string' ? route.params.albumId : undefined
        const album = origin?.album
        const ms = ownDraft ? state.localAudioDraftDuration : undefined
        const initialDuration = typeof ms === 'number' && Number.isInteger(ms) && ms > 0 && ms <= 86400000 ? ms / 1000 : undefined
        return { kind: 'recording', key, target: { releaseId, initialTitle, initialDuration, artists: album?.id === releaseId ? album?.artistCredits : undefined } }
      }
    }
  })
  const supportingArtist = computed(() => route.name === 'artist-create' && route.query.credit === '1' && !!parent.value)
  const main = computed(() => supportingArtist.value ? parent.value : entry.value)
  let refreshOnReturn = false

  watch(() => route.meta.section, (section) => {
    if (section === 'catalog-editor') return
    parent.value = undefined
    origin = undefined
    if (!refreshOnReturn) return
    refreshOnReturn = false
    void refresh()
  }, { flush: 'post' })

  function open(location: RouteLocationRaw, album?: CatalogDestination) {
    parent.value = undefined
    origin = { path: route.fullPath, album }
    void router.push(location)
  }
  function create() {
    if (view.value.kind === 'release')
      open({ name: 'recording-create', params: { albumId: view.value.id } }, view.value)
  }
  function edit(id: string) {
    open({ name: 'recording-edit', params: { id } })
  }
  function artist(id?: string) {
    open(id ? { name: 'artist-edit', params: { id } } : { name: 'artist-create' })
  }
  function album(id?: string) {
    open(id ? { name: 'album-edit', params: { id } } : { name: 'album-create' })
  }
  function edition(id: string) {
    void router.replace({ name: 'album-edition', params: { id } })
  }
  function createCredit() {
    if (!main.value || main.value.kind === 'artist') return
    parent.value = main.value
    void router.push({ name: 'artist-create', query: { credit: '1' } })
  }
  function close() {
    if (supportingArtist.value || (origin && router.options.history.state.back === origin.path)) {
      router.back()
      return
    }
    const target = entry.value
    const albumId = target?.kind === 'album' ? target.target.id : target?.kind === 'recording' ? target.target.releaseId : undefined
    const artistId = target?.kind === 'artist' ? target.id : undefined
    const fallback: RouteLocationRaw = albumId ? { name: 'release', params: { id: albumId } }
      : artistId ? { name: 'artist', params: { id: artistId } }
        : { name: target?.kind === 'artist' ? 'library-artists' : target?.kind === 'album' ? 'library-albums' : 'catalog' }
    void router.replace(origin?.path ?? fallback)
  }
  function finish(recording = true) {
    refreshOnReturn = true
    if (recording) notifySaved()
    close()
  }

  function show(destination: CatalogDestination) {
    refreshOnReturn = true
    void router.replace(catalogLocation(destination))
  }

  const navigation = { main, supportingArtist, create, edit, close, finish, show, artist, album, edition, createCredit }
  provide(key, navigation)
  return navigation
}

export function catalogEditorNavigation() {
  return inject<Nav>(key)
}
