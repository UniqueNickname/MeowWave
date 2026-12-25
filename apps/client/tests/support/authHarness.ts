import { invoke } from '@tauri-apps/api/core'
import { afterEach, beforeEach, expect, vi } from 'vitest'
import { createApp } from 'vue'
import App from '../../src/app/App.vue'
import { createWorkspaceRouter } from '../../src/pages/workspace/model/workspaceRouter'
import { createAppI18n } from '../../src/shared/i18n'

export const mount = document.createElement('div')
export const user = {
  id: 'b6f128db-af80-46c9-b3c1-8c72dd31bb30',
  username: 'Listener',
  role: 'user',
  status: 'active',
  version: 1,
}
export const windows = {
  id: '98aa7563-af80-46c9-b3c1-8c72dd31bb30',
  name: 'MeowWave for Windows',
  platform: 'windows',
  last_seen_at: '2026-12-04T00:00:00Z',
}
export const android = {
  id: '09ae7563-af80-46c9-b3c1-8c72dd31bb30',
  name: 'MeowWave for Android',
  platform: 'android',
  last_seen_at: '2026-12-03T00:00:00Z',
}
export const recording = {
  kind: 'recording',
  recording: {
    id: '98aa7563-af80-46c9-b3c1-8c72dd31bb30',
    title: 'Moonlit Signal',
    artists: [{ id: '09ae7563-af80-46c9-b3c1-8c72dd31bb30', name: 'Meadow Lines' }],
    duration_ms: 123000,
    version_kind: 'live',
  },
}
let app: ReturnType<typeof createApp>
let router: ReturnType<typeof createWorkspaceRouter>

export function getRouter() {
  return router
}

beforeEach(async () => {
  history.replaceState(null, '', location.pathname)
  localStorage.clear()
  vi.mocked(invoke).mockReset()
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    // Existing discovery fallback fixtures model metadata providers that do
    // not expose a canonical import. New Storage-path tests override this.
    if (command === 'queue_discovery_download') throw new Error('EXTERNAL_PROVIDER_UNAVAILABLE')
    if (command === 'download_inventory_snapshot') {
      // Preserve the test's local-file fixtures while modelling the real
      // IPC's unchanged-revision and separate availability responses.
      const files = await vi.mocked(invoke)('download_list')
      const items = Array.isArray(files) ? files : []
      const revision = JSON.stringify(items)
      if (args && 'recordingIds' in args && Array.isArray(args.recordingIds)) {
        const ids = new Set(args.recordingIds)
        return { revision, items: items.filter(item => ids.has(item.recording_id)) }
      }
      if (args && 'preview' in args && args.preview) return { revision, items: items.slice(0, 40), preview_total: items.length }
      if (args && 'reconcile' in args && args.reconcile) return { revision, unavailable_ids: [] }
      return args && 'knownRevision' in args && args.knownRevision === revision ? { revision } : { revision, items }
    }
    if (command === 'music_source_settings') return { policy: { playback: {}, download: {} }, providers: [] }
    if (command === 'import_jobs') return { scope: 'test-profile', jobs: [] }
    if (command === 'native_runtime') return { platform: 'windows', architecture: 'x86_64', version: '0.1.0' }
    if (command === 'auth_connect') return user
    if (command === 'discovery_track_states') {
      const { discoveryIds } = args as { discoveryIds: string[] }
      return Object.fromEntries(discoveryIds.map(id => [id, { kind: 'missing' }]))
    }
    if (command === 'catalog_discovery') return { artists: [], albums: [], tracks: [], partial: false, next_offset: null }
    if (command === 'metadata_search') return { data: { recordings: [] }, stale: false }
    if (command === 'catalog_page') return { items: [], next_cursor: null }
    if (command === 'match_discovery_candidates') {
      // The native matcher is covered by Rust tests; mock its response for exact fixture rows.
      const { candidate, tracks } = args as { candidate: { title: string, artist: string }, tracks: { title: string, channel: string | null }[] }
      return tracks.filter(track => track.title === candidate.title && track.channel === candidate.artist)
    }
    if (command === 'search_music' || command === 'lookup_music_sources') return []
    if (command === 'check_music_source') return true
    if (command === 'followed_artists') return []
    if (command === 'discovery_album_state') return { active: false, pending: false, conflict: false }
    if (command === 'followed_artist_state') return { active: false, pending: false, conflict: false }
    if (command === 'playlist_page') return { items: [], next_cursor: null }
    if (command === 'playlist_removal_conflicts') return []
    if (command === 'playlist_creation_conflicts') return []
    if (command === 'playlist_rename_conflicts') return []
    if (command === 'like_conflicts') return []
    if (command === 'auth_devices') {
      return args && 'cursor' in args && args.cursor
        ? { items: [android], current_device_id: windows.id, next_cursor: null }
        : { items: [windows], current_device_id: windows.id, next_cursor: 'opaque-cursor' }
    }
    return null
  })
  router = createWorkspaceRouter()
  app = createApp(App).use(createAppI18n('en')).use(router)
  document.body.append(mount)
  app.mount(mount)
  await vi.waitFor(() => expect(mount.querySelector('#auth-username')).not.toBeNull())
})

afterEach(() => {
  app.unmount()
  mount.remove()
})

export function enter(id: string, value: string) {
  const control = mount.querySelector<HTMLInputElement>(id)!
  control.value = value
  control.dispatchEvent(new Event('input', { bubbles: true }))
}

export function submit(selector: string) {
  mount.querySelector(selector)!.dispatchEvent(new Event('submit', { bubbles: true, cancelable: true }))
}

export async function signIn() {
  enter('#auth-username', 'Listener')
  enter('#auth-password', 'synthetic local password')
  submit('form')
  await vi.waitFor(() => expect(mount.querySelector('#catalog-query')).not.toBeNull())
}

export async function openCatalogLibrary() {
  mount.querySelector<HTMLButtonElement>('#open-library')!.click()
  await vi.waitFor(() => expect(mount.querySelector('#library-playlists-card')).not.toBeNull())
}

export async function openCatalogSearch(query = 'Moonlit Signal') {
  enter('#catalog-query', query)
  submit('#catalog-search')
  await vi.waitFor(() => expect(location.hash).toContain('search'))
}

export function unmountApp() {
  app.unmount()
}

export function mountApp() {
  router = createWorkspaceRouter()
  app = createApp(App).use(createAppI18n('en')).use(router)
  app.mount(mount)
}

export async function openTrackMenu(title: string) {
  const selector = `main [aria-label="More actions for ${title}"]`
  await vi.waitFor(() => expect(mount.querySelector(selector)).not.toBeNull())
  mount.querySelector<HTMLButtonElement>(selector)!.click()
  await vi.waitFor(() => expect(mount.querySelector(`main [role="menu"][aria-label="More actions for ${title}"]`)).not.toBeNull())
}

export async function openAccountSettings() {
  mount.querySelector<HTMLButtonElement>('#open-account')!.click()
  const item = '[role="menuitem"][aria-label="Account"]'
  await vi.waitFor(() => expect(mount.querySelector(item)).not.toBeNull())
  mount.querySelector<HTMLButtonElement>(item)!.click()
}

export async function openQueueAction(title: string, label: string) {
  const selector = `#playback-panel [aria-label="More actions for ${title}"]`
  await vi.waitFor(() => expect(mount.querySelector(selector)).not.toBeNull())
  mount.querySelector<HTMLButtonElement>(selector)!.click()
  const action = `main [role="menuitem"][aria-label="${label}"]`
  await vi.waitFor(() => expect(mount.querySelector(action)).not.toBeNull())
  mount.querySelector<HTMLButtonElement>(action)!.click()
}

export async function submitAudioSearch() {
  submit('#catalog-search')
  await vi.waitFor(() => expect(mount.querySelector('#search-audio-files')).not.toBeNull())
  mount.querySelector<HTMLButtonElement>('#search-audio-files')!.click()
}
