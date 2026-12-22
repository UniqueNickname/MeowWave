import type { RouteLocationNormalizedLoaded, RouteLocationRaw, RouteRecordRaw, RouterHistory } from 'vue-router'
import type { CatalogView } from '../../../shared/platform'
import type { CatalogArtist } from '../../../shared/platform/catalog'
import type { RadioLaunchSeed } from '../../../shared/platform/recommendations'
import type { WorkspaceSection } from './section'
import { createRouter, createWebHashHistory } from 'vue-router'

const LOCAL_CATALOG_ID = /^[A-Z0-9]{22}$/i

const sectionPaths: Record<Exclude<WorkspaceSection, 'catalog-editor'>, string> = {
  'catalog': '/',
  'library': '/library',
  'library-playlists': '/library/playlists',
  'library-albums': '/library/albums',
  'library-artists': '/library/artists',
  'settings': '/settings',
  'general-settings': '/settings/general',
  'source-settings': '/settings/sources',
  'storage-settings': '/settings/storage',
  'recommendation-settings': '/settings/recommendations',
  'ai-settings': '/settings/ai',
  'account': '/settings/account',
  'import': '/settings/transfer',
  'downloads': '/downloads',
  'radio': '/radio',
  'history': '/history',
  'frequent': '/frequent',
}

// The shell owns the player, queue, and account session. Routes select its
// content without remounting that shell or creating a second history stack.
const RouteMarker = { render: () => null }

function record(name: string, path: string, section: WorkspaceSection): RouteRecordRaw {
  return { name, path, component: RouteMarker, meta: { section } }
}

export function createWorkspaceRouter(history: RouterHistory = createWebHashHistory()) {
  return createRouter({
    history,
    routes: [
      ...Object.entries(sectionPaths).map(([name, path]) => record(name, path, name as WorkspaceSection)),
      record('search', '/search', 'catalog'),
      record('thematic-list', '/recommendations/thematic', 'catalog'),
      record('radio-list', '/recommendations/radio', 'radio'),
      record('wave', '/wave', 'radio'),
      record('radio-preparing', '/radio/preparing', 'radio'),
      record('radio-seed', '/radio/:kind(artist|recording|discovery_artist)/:id', 'radio'),
      record('daily-current', '/recommendations/daily', 'catalog'),
      record('weekly-current', '/recommendations/weekly', 'catalog'),
      record('recommendation', '/recommendations/:kind(daily_mix|weekly_releases|thematic)/:id', 'catalog'),
      record('liked', '/library/liked', 'catalog'),
      record('playlist', '/playlist/:id', 'catalog'),
      record('artist-create', '/library/artists/new', 'catalog-editor'),
      record('artist-edit', '/artist/:id/edit', 'catalog-editor'),
      record('album-create', '/library/albums/new', 'catalog-editor'),
      record('album-edit', '/album/:id/edit', 'catalog-editor'),
      record('album-edition', '/album/:id/editions/new', 'catalog-editor'),
      record('recording-create', '/album/:albumId/song/new', 'catalog-editor'),
      record('recording-edit', '/song/:id/edit', 'catalog-editor'),
      record('artist', '/artist/:id', 'catalog'),
      record('release', '/album/:id', 'catalog'),
      record('local-entity', '/catalog/local/:scope(artist|release|recording)/:id', 'catalog'),
      record('discovery-artist', '/discovery/artist/:id', 'catalog'),
      record('discovery-release', '/discovery/album/:id', 'catalog'),
      { path: '/settings/data-sources', redirect: { name: 'source-settings', query: { scope: 'global' } } },
      { path: '/account', redirect: { name: 'account' } },
      { path: '/import', redirect: { name: 'import' } },
      { path: '/:pathMatch(.*)*', redirect: { name: 'catalog' } },
    ],
  })
}

export function routeSection(route: RouteLocationNormalizedLoaded): WorkspaceSection {
  return (route.meta.section as WorkspaceSection | undefined) ?? 'catalog'
}

export function sectionLocation(section: WorkspaceSection): RouteLocationRaw {
  return { name: section }
}

export function playlistLocation(id: string): RouteLocationRaw {
  return { name: 'playlist', params: { id } }
}

export function catalogLocation(view: CatalogView): RouteLocationRaw {
  if (view.kind === 'search') return { name: 'search', query: { q: view.query, filter: view.filter } }
  if (view.kind === 'recent') return sectionLocation('catalog')
  if (view.kind === 'liked') return { name: view.kind }
  if (view.kind === 'local_entity') return { name: 'local-entity', params: { scope: view.scope, id: view.id }, query: { title: view.title } }
  if (view.kind === 'discovery') return {
    name: `discovery-${view.scope}`, params: { id: view.id }, query: { title: view.title },
  }
  if ('id' in view) return {
    name: view.kind, params: { id: view.id },
    query: {
      title: view.title, group: view.groupId, artist: view.artist, year: view.year,
      credits: view.artistCredits?.length ? JSON.stringify(view.artistCredits.map(({ id, name, discovery_id }) => ({ id, name, discovery_id }))) : undefined,
    },
  }
  return sectionLocation('catalog')
}

function readArtistCredits(value: unknown): CatalogArtist[] | undefined {
  if (typeof value !== 'string') return undefined
  try {
    const parsed: unknown = JSON.parse(value)
    if (!Array.isArray(parsed)) return undefined
    return parsed.filter((credit): credit is CatalogArtist => Boolean(credit && typeof credit.id === 'string'
      && credit.id && typeof credit.name === 'string' && credit.name
      && (credit.discovery_id == null || typeof credit.discovery_id === 'string')))
  } catch {
    return undefined
  }
}

export function readCatalogRoute(route: RouteLocationNormalizedLoaded): CatalogView {
  const name = route.name
  const string = (value: unknown) => typeof value === 'string' ? value : undefined
  if (name === 'search') {
    const query = string(route.query.q)?.trim().slice(0, 200) ?? ''
    const filter = string(route.query.filter)
    if (!query) return { kind: 'recent' }
    return { kind: 'search', query, filter: filter === 'recording' || filter === 'artist' || filter === 'release' ? filter : undefined }
  }
  if (name === 'liked') return { kind: name }
  const id = string(route.params.id)
  if (id) {
    const title = string(route.query.title) || id
    if (name === 'local-entity' && LOCAL_CATALOG_ID.test(id)) {
      const scope = string(route.params.scope)
      if (scope === 'artist' || scope === 'release' || scope === 'recording') return { kind: 'local_entity', scope, id, title }
    }
    if (name === 'artist' || name === 'release') return {
      kind: name, id, title,
      groupId: string(route.query.group), artist: string(route.query.artist), year: string(route.query.year),
      ...(name === 'release' && route.query.credits ? { artistCredits: readArtistCredits(route.query.credits) } : {}),
    }
    if (name === 'discovery-artist' || name === 'discovery-release') return {
      kind: 'discovery', scope: name === 'discovery-artist' ? 'artist' : 'release', id, title,
    }
  }
  return { kind: 'recent' }
}

export function readRecommendationRoute(route: RouteLocationNormalizedLoaded): { kind: 'daily_mix' | 'weekly_releases' | 'thematic' | 'acoustic' | 'discovery' | 'forgotten'; id: string } | undefined {
  const { kind, id } = route.params
  if (route.name !== 'recommendation' || typeof id !== 'string' || (kind !== 'daily_mix' && kind !== 'weekly_releases' && kind !== 'thematic' && kind !== 'acoustic' && kind !== 'discovery' && kind !== 'forgotten')) return undefined
  return { kind, id }
}

export function readRadioRoute(route: RouteLocationNormalizedLoaded): { kind: RadioLaunchSeed; id: string; title?: string } | undefined {
  const { kind, id } = route.params
  if (route.name !== 'radio-seed' || typeof id !== 'string'
    || (kind !== 'artist' && kind !== 'recording' && kind !== 'discovery_artist')) return undefined
  return { kind, id, title: typeof route.query.title === 'string' ? route.query.title : undefined }
}
