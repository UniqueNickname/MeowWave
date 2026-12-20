import type { Ref } from 'vue'
import type { RouteLocationNormalizedLoaded, RouteLocationRaw, Router } from 'vue-router'
import type { CatalogDestination, CatalogView } from '../../../shared/platform'
import type { RecordingEditorTarget } from './useRecordingEditor'
import { computed, watch } from 'vue'
import { catalogLocation } from './workspaceRouter'

export function useRecordingEditorNavigation(router: Router, route: RouteLocationNormalizedLoaded, view: Ref<CatalogView>, refresh: () => Promise<void>, notifySaved: () => void) {
  let source: { path: string; editor: string; location: RouteLocationRaw; album?: CatalogDestination } | undefined
  const target = computed<RecordingEditorTarget | undefined>(() => {
    if (route.name === 'recording-edit' && typeof route.params.id === 'string') return { id: route.params.id, focusCover: route.query.artwork === '1' }
    if (route.name !== 'recording-create' || typeof route.params.albumId !== 'string') return
    const album = source?.album
    return { releaseId: route.params.albumId, artists: album?.id === route.params.albumId ? album.artistCredits : undefined }
  })
  let refreshOnReturn = false
  watch(() => route.meta.section, (section) => {
    if (section === 'recording-editor' || !refreshOnReturn) return
    refreshOnReturn = false
    void refresh()
  }, { flush: 'post' })

  function open(location: RouteLocationRaw, album?: CatalogDestination) {
    source = { path: route.fullPath, editor: router.resolve(location).fullPath, location: route.fullPath, album }
    void router.push(location)
  }
  function create() {
    if (view.value.kind === 'release')
      open({ name: 'recording-create', params: { albumId: view.value.id } }, view.value)
  }
  function edit(id: string, focusCover = false) {
    open({ name: 'recording-edit', params: { id }, query: focusCover ? { artwork: '1' } : undefined })
  }
  function close() {
    if (source?.editor === route.fullPath && router.options.history.state.back === source.path) {
      router.back()
      return
    }
    const location = source?.editor === route.fullPath ? source.location
      : target.value?.releaseId ? catalogLocation({ kind: 'release', id: target.value.releaseId, title: '' })
        : { name: 'catalog' }
    void router.replace(location)
  }
  function finish() {
    refreshOnReturn = true
    notifySaved()
    close()
  }
  return { target, close, create, edit, finish }
}
