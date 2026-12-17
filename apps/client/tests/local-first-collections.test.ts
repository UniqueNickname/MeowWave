import type { DiscoveryResult, DiscoveryTrack } from '../src/shared/platform'
import { invoke } from '@tauri-apps/api/core'
import { describe, expect, it, vi } from 'vitest'
import { getRouter, mount, recording, signIn } from './support/authHarness'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn(), isTauri: () => true }))

function deferred<T>() {
  let resolve!: (value: T) => void
  const promise = new Promise<T>(done => { resolve = done })
  return { promise, resolve }
}

function mainText() {
  return mount.querySelector('main')?.textContent ?? ''
}

describe('local-first collection navigation', () => {
  it('renders a cached canonical album and restores it while a refresh is pending', async () => {
    const local = { items: [recording], next_cursor: null, cached: true }
    const remote = deferred<typeof local>()
    const fallback = vi.mocked(invoke).getMockImplementation()!
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'catalog_page' && (args as { view: { kind: string } }).view.kind === 'release') {
        return (args as { localOnly?: boolean }).localOnly ? local : remote.promise
      }
      return fallback(command, args)
    })
    await signIn()
    const router = getRouter()
    await router.push({ name: 'release', params: { id: 'album' }, query: { title: 'Album' } })
    await vi.waitFor(() => expect(mainText()).toContain(recording.recording.title))
    expect(mainText()).not.toContain('Loading catalog')
    await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith('catalog_page', { view: { kind: 'release', id: 'album' }, cursor: null, requestId: expect.any(String) }))
    await router.push({ name: 'catalog' })
    router.back()
    await vi.waitFor(() => expect(router.currentRoute.value.name).toBe('release'))
    await vi.waitFor(() => expect(mainText()).toContain(recording.recording.title))
    expect(mainText()).not.toContain('Loading catalog')
    remote.resolve({ ...local, cached: false, items: [{ ...recording, recording: { ...recording.recording, title: 'Updated track' } }] })
    await vi.waitFor(() => expect(mainText()).toContain('Updated track'))
  })

  it('renders a local playlist while the remote revision is still being fetched', async () => {
    const playlist = { id: 'mix', title: 'Desk Mix', revision: 3, item_count: 1 }
    const item = { id: 'position', recording_id: recording.recording.id, position: 0, recording: recording.recording }
    const local = { playlist, items: [item], next_cursor: null, cached: true }
    const remote = deferred<typeof local>()
    const fallback = vi.mocked(invoke).getMockImplementation()!
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'playlist_page') return { items: [playlist], next_cursor: null, cached: false }
      if (command === 'playlist_items') return (args as { localOnly?: boolean }).localOnly ? local : remote.promise
      return fallback(command, args)
    })
    await signIn()
    const router = getRouter()
    await router.push({ name: 'playlist', params: { id: playlist.id } })
    await vi.waitFor(() => expect(mainText()).toContain(recording.recording.title))
    await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith('playlist_items', { playlistId: playlist.id, version: null, cursor: null, requestId: expect.any(String) }))
    expect(mainText()).not.toContain('Loading playlist')
    await router.push({ name: 'catalog' })
    router.back()
    await vi.waitFor(() => expect(router.currentRoute.value.name).toBe('playlist'))
    await vi.waitFor(() => expect(mainText()).toContain(recording.recording.title))
    expect(mainText()).not.toContain('Loading playlist')
    remote.resolve({ ...local, cached: false, playlist: { ...playlist, revision: 4 }, items: [{ ...item, recording: { ...item.recording, title: 'Refreshed track' } }] })
    await vi.waitFor(() => expect(mainText()).toContain('Refreshed track'))
  })

  it('shows a cached discovery album before the network response', async () => {
    const artist = { id: '123', name: 'Example Band', artwork: null }
    const album = { id: '456', title: 'Example Album', artist, artwork: null, release_type: 'album' }
    const track: DiscoveryTrack = { id: '789', title: 'Cached song', artist, album, duration_ms: 180000, explicit: false }
    const local: DiscoveryResult = { artists: [artist], albums: [album], tracks: [track], partial: false, next_offset: null }
    const remote = deferred<DiscoveryResult>()
    const fallback = vi.mocked(invoke).getMockImplementation()!
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'catalog_discovery' && (args as { request: { scope?: string } }).request.scope === 'release') {
        return (args as { localOnly?: boolean }).localOnly ? local : remote.promise
      }
      return fallback(command, args)
    })
    await signIn()
    await getRouter().push({ name: 'discovery-release', params: { id: album.id }, query: { title: album.title } })
    await vi.waitFor(() => expect(mount.querySelector('[data-discovery-track="789"]')).not.toBeNull())
    expect(mainText()).not.toContain('Loading catalog')
    await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith('catalog_discovery', { request: { scope: 'release', id: album.id, offset: 0 }, requestId: expect.any(String) }))
    remote.resolve({ ...local, tracks: [{ ...track, title: 'Updated discovery song' }] })
    await vi.waitFor(() => expect(mainText()).toContain('Updated discovery song'))
  })
})
