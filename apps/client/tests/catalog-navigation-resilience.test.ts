import type { DiscoveryResult, DownloadItem } from '../src/shared/platform'
import { invoke } from '@tauri-apps/api/core'
import { expect, it, vi } from 'vitest'
import { getRouter, mount, signIn } from './support/authHarness'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn(), isTauri: () => true }))

const artist = { id: '123', name: 'Band', artwork: null }
const album = { id: '456', title: 'Saved album', artist, artwork: null, release_type: 'album' }
const track = { id: '789', title: 'Saved song', artist, album, duration_ms: 180000, explicit: false, contributors: [artist] }
const saved: DownloadItem = {
  recording_id: '98aa7563-af80-46c9-b3c1-8c72dd31bb30',
  title: track.title, size_bytes: 4096, duration_ms: track.duration_ms,
  artist: artist.name, album: album.title,
  discovery_track_id: track.id, discovery_artist_id: artist.id, discovery_album_id: album.id,
}
const result: DiscoveryResult = { artists: [artist], albums: [album], tracks: [track], partial: false, next_offset: null }

function discoveryRequests() {
  return vi.mocked(invoke).mock.calls.filter(([command]) => command === 'catalog_discovery')
    .map(([, args]) => (args as { request: { scope?: string; id?: string } }).request)
}

it('opens an album from an artist and another artist without hidden album requests or a playlist reset', async () => {
  const fallback = vi.mocked(invoke).getMockImplementation()!
  const other = { ...artist, id: '124', name: 'Another band' }
  const albums = [album, ...Array.from({ length: 30 }, (_, index) => ({ ...album, id: String(800 + index), title: `Other album ${index}` }))]
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === 'download_list') return [saved]
    if (command === 'catalog_discovery') {
      const request = (args as { request: { scope: string; id: string } }).request
      if (request.scope === 'artist' && request.id === artist.id) return { ...result, albums }
      if (request.scope === 'release' && request.id === album.id) return result
      if (request.scope === 'artist' && request.id === other.id) return { ...result, artists: [other], albums: [], tracks: [] }
      throw new Error(`Unexpected discovery request: ${request.scope}:${request.id}`)
    }
    return fallback(command, args)
  })
  await signIn()
  const router = getRouter()
  await router.push({ name: 'discovery-artist', params: { id: artist.id }, query: { title: artist.name } })
  const card = () => mount.querySelector<HTMLButtonElement>('#catalog-discovery button:has([title="Saved album"])')
  await vi.waitFor(() => expect(card()?.querySelector('[data-release-download-status]')?.getAttribute('data-release-download-status')).toBe('partial'))
  expect(discoveryRequests().map(request => request.id)).toEqual([artist.id])
  card()!.click()
  await vi.waitFor(() => expect(mount.querySelector('#catalog-discovery')?.textContent).toContain(track.title))
  await vi.waitFor(() => expect(router.currentRoute.value.name).toBe('discovery-release'))
  await router.push({ name: 'discovery-artist', params: { id: other.id }, query: { title: other.name } })
  await vi.waitFor(() => expect(discoveryRequests().map(request => request.id)).toEqual([artist.id, album.id, other.id]))
  await router.push({ name: 'discovery-artist', params: { id: artist.id }, query: { title: artist.name } })
  await vi.waitFor(() => expect(card()?.querySelector('[data-release-download-status]')?.getAttribute('data-release-download-status')).toBe('complete'))
  expect(discoveryRequests().map(request => request.id)).toEqual([artist.id, album.id, other.id, artist.id])
})

it('shows downloaded tracks while an album metadata request is pending and after it fails', async () => {
  const fallback = vi.mocked(invoke).getMockImplementation()!
  let fail!: (reason: string) => void
  const pending = new Promise<DiscoveryResult>((_, reject) => { fail = reject })
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === 'download_list') return [saved]
    if (command === 'catalog_discovery') return pending
    return fallback(command, args)
  })
  await signIn()
  await getRouter().push({ name: 'discovery-release', params: { id: album.id }, query: { title: album.title } })
  try {
    await vi.waitFor(() => expect(mount.querySelector('main')?.textContent).toContain(track.title))
    expect(mount.querySelector<HTMLButtonElement>('main [aria-label="Play Saved song"]')?.disabled).toBe(false)
  } finally {
    fail('SERVICE_UNAVAILABLE')
  }
  await vi.waitFor(() => expect(mount.querySelector('main')?.textContent).toContain(track.title))
})
