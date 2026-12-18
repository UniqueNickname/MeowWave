import type { Ref } from 'vue'
import type { Account, CatalogFilter, CatalogNavigationDestination, CatalogView, Playlist } from '../../../shared/platform'
import { computed, ref, watch } from 'vue'
import { useRoute, useRouter } from 'vue-router'
import { useCurrentRecommendationRoute } from './useCurrentRecommendationRoute'
import { useWorkspaceScroll } from './useWorkspaceScroll'
import { catalogLocation, playlistLocation, readCatalogRoute, readRadioRoute, readRecommendationRoute } from './workspaceRouter'

const SPOTIFY_ARTIST_PATH = /^\/(?:intl-[a-z]{2}\/)?artist\/([A-Za-z0-9]{22})\/?$/

function spotifyArtistId(term: string): string | undefined {
  try {
    const url = new URL(term)
    if (url.origin !== 'https://open.spotify.com' || url.username || url.password) return
    return SPOTIFY_ARTIST_PATH.exec(url.pathname)?.[1]
  } catch {
    return undefined
  }
}

interface Options {
  status: () => Account['status']
  accountId: () => string
  playlists: () => readonly Playlist[]
  refreshPlaylist: (playlist: Playlist) => void
  view: Ref<CatalogView>
  show: (view: CatalogView) => unknown
  navigateCatalog: (view: CatalogView, history: boolean) => unknown
}

export function useWorkspaceNavigation(options: Options) {
  const { view } = options
  const router = useRouter()
  const route = useRoute()
  const selectedPlaylist = ref<Playlist>()
  const query = ref('')
  const searchRevision = ref(0)
  const mainScroll = ref<HTMLElement>()
  const { isHistoryNavigation } = useWorkspaceScroll(mainScroll)
  const recommendationRoute = computed(() => readRecommendationRoute(route))
  const radioRoute = computed(() => readRadioRoute(route))
  useCurrentRecommendationRoute(route, router, options.status)
  const canBack = computed(() => Boolean(route.fullPath && router.options.history.state.back))
  const canForward = computed(() => Boolean(route.fullPath && router.options.history.state.forward))
  let pendingPlaylist: Playlist | undefined
  let pendingView: CatalogView | undefined

  function openPlaylist(playlist: Playlist) {
    if (route.name === 'playlist' && route.params.id === playlist.id) {
      options.refreshPlaylist(playlist)
      return
    }
    pendingPlaylist = playlist
    void router.push(playlistLocation(playlist.id))
  }

  function openLikedTracks() {
    openView({ kind: 'liked' })
  }

  function search() {
    const term = query.value.trim()
    if (!term) {
      openHome()
      return
    }
    const artist = spotifyArtistId(term)
    if (artist) {
      openView({ kind: 'local_entity', scope: 'artist', id: artist, title: 'Spotify' })
      return
    }
    openView({ kind: 'search', query: term })
  }

  function filterResults(filter?: CatalogFilter) {
    if (view.value.kind === 'search' && filter !== view.value.filter) {
      openView({ kind: 'search', query: view.value.query, ...(filter ? { filter } : {}) })
    }
  }

  function openView(destination: CatalogView) {
    const target = catalogLocation(destination)
    if (router.resolve(target).fullPath === route.fullPath) {
      if (destination.kind === 'search') searchRevision.value++
      options.show(destination)
      return
    }
    pendingView = destination
    void router.push(target)
  }

  function openCatalog(destination: CatalogNavigationDestination) {
    openView(destination)
  }

  function openHome() {
    openView({ kind: 'recent' })
  }

  // Keep the home tree (including its artwork and scrollable shelves) alive
  // while navigating through other pages of the same workspace.
  const homeVisible = computed(() => options.status() === 'active' && (route.path === '/' || route.name === 'thematic-list'))

  function navigateHistory(direction: -1 | 1) {
    router.go(direction)
  }

  function syncRoutes(closePicker: () => void) {
    watch([() => route.fullPath, () => route.name, options.status, options.accountId], () => {
      if (options.status() !== 'active' || (route.meta.section !== 'catalog' && route.name !== 'library')) return
      closePicker()
      if (recommendationRoute.value) {
        selectedPlaylist.value = undefined
        query.value = ''
        return
      }
      if (route.name === 'playlist' && typeof route.params.id === 'string') {
        const id = route.params.id
        selectedPlaylist.value = pendingPlaylist?.id === id ? pendingPlaylist
          : options.playlists().find(item => item.id === id) ?? { id, title: '', revision: 0, item_count: 0 }
        pendingPlaylist = undefined
        query.value = ''
        return
      }
      selectedPlaylist.value = undefined
      const target = pendingView && router.resolve(catalogLocation(pendingView)).fullPath === route.fullPath
        ? pendingView : readCatalogRoute(route)
      pendingView = undefined
      query.value = target.kind === 'search' ? target.query : ''
      if (target.kind === 'search' && (view.value.kind !== 'search' || view.value.query !== target.query)) searchRevision.value++
      options.navigateCatalog(target, isHistoryNavigation())
    }, { immediate: true })
  }

  return {
    router, route, selectedPlaylist, query, searchRevision, mainScroll, recommendationRoute, radioRoute,
    canBack, canForward, homeVisible, openPlaylist, openLikedTracks, search, filterResults,
    openView, openCatalog, openHome, navigateHistory, syncRoutes,
  }
}
