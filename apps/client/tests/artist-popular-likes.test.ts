import type { DiscoveryResult, DiscoveryTrack } from '../src/shared/platform'
import { invoke } from '@tauri-apps/api/core'
import { expect, it, vi } from 'vitest'
import { getRouter, mount, recording, signIn } from './support/authHarness'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn(), isTauri: () => true }))

it('restores saved likes for popular tracks and albums without resolving audio', async () => {
  const artist = { id: '123', name: 'Band', artwork: null }
  const album = { id: '456', title: 'Album', artist, artwork: null, release_type: 'album' }
  const tracks: DiscoveryTrack[] = Array.from({ length: 10 }, (_, index) => ({
    id: String(800 + index), title: `Popular ${index + 1}`, artist, album, duration_ms: 180000, explicit: false,
  }))
  const catalog: DiscoveryResult = { artists: [artist], albums: [album], tracks, partial: false, next_offset: null }
  const fallback = vi.mocked(invoke).getMockImplementation()!
  const likedIds = new Set(['800', '805'])
  let allowFirstRead!: () => void
  const firstRead = new Promise<void>((resolve) => { allowFirstRead = resolve })
  const canonicalId = (id: string) => `${recording.recording.id.slice(0, -3)}${id}`
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === 'catalog_discovery') return catalog
    if (command === 'download_list') return [{ recording_id: canonicalId('801'), title: 'Popular 2', duration_ms: 180000, size_bytes: 4096 }]
    if (command === 'download_queue') return [{ operation_id: 'synthetic', recording_id: canonicalId('803'), title: 'Popular 4', phase: 'queued', error: null }]
    if (command === 'discovery_track_states') {
      await firstRead
      const { discoveryIds } = args as { discoveryIds: string[] }
      return Object.fromEntries(discoveryIds.map(id => [id, id === '802'
        ? { kind: 'missing' }
        : { kind: 'known', recording: {
            ...recording.recording, id: canonicalId(id), like: { active: likedIds.has(id), pending: false, conflict: false },
          } }]))
    }
    if (command === 'set_liked') {
      const { recordingId, active } = args as { recordingId: string; active: boolean }
      if (active) likedIds.add(recordingId.slice(-3))
      else likedIds.delete(recordingId.slice(-3))
      return null
    }
    return fallback(command, args)
  })

  await signIn()
  const router = getRouter()
  const destination = { name: 'discovery-artist', params: { id: artist.id }, query: { title: artist.name } }
  const heart = (index: number) => mount.querySelector(`[data-discovery-track="${800 + index}"] [aria-label="Like Popular ${index + 1}"]`)
  await router.push(destination)
  await vi.waitFor(() => expect(heart(0)?.getAttribute('aria-busy')).toBe('true'))
  expect(heart(0)?.getAttribute('aria-pressed')).toBeNull()
  allowFirstRead()
  await vi.waitFor(() => expect(heart(0)?.getAttribute('aria-pressed')).toBe('true'))
  expect(heart(1)?.getAttribute('aria-pressed')).toBe('false')
  expect(heart(2)?.getAttribute('aria-pressed')).toBeNull()
  expect((heart(2) as HTMLButtonElement).disabled).toBe(false)
  await vi.waitFor(() => expect(mount.querySelector('[data-discovery-track="801"] [aria-label="Popular 2 downloaded"]')).not.toBeNull())
  await vi.waitFor(() => expect(mount.querySelector('[data-discovery-track="803"] [aria-label="Downloading Popular 4"]')).not.toBeNull())
  expect(heart(0)?.querySelector('svg')?.getAttribute('fill')).toBe('currentColor')
  expect(invoke).toHaveBeenCalledWith('discovery_track_states', { discoveryIds: ['800', '801', '802', '803', '804'] })
  mount.querySelector<HTMLButtonElement>('#artist-popular-toggle')!.click()
  await vi.waitFor(() => expect(heart(5)?.getAttribute('aria-pressed')).toBe('true'))

  ;(heart(0) as HTMLButtonElement).click()
  await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith('set_liked', expect.objectContaining({ recordingId: canonicalId('800'), active: false })))
  await vi.waitFor(() => expect(heart(0)?.getAttribute('aria-pressed')).toBe('false'))
  const requests = () => vi.mocked(invoke).mock.calls.filter(([name]) => name === 'discovery_track_states').length
  const beforeReopen = requests()
  await router.push({ name: 'discovery-release', params: { id: album.id }, query: { title: album.title } })
  await vi.waitFor(() => expect(mount.querySelector('#workspace-heading')?.textContent?.trim()).toBe(album.title))
  await vi.waitFor(() => expect(heart(5)?.getAttribute('aria-pressed')).toBe('true'))
  expect(heart(0)?.getAttribute('aria-pressed')).toBe('false')
  expect(heart(1)?.getAttribute('aria-pressed')).toBe('false')
  expect(heart(5)?.querySelector('svg')?.getAttribute('fill')).toBe('currentColor')

  await router.push(destination)
  await vi.waitFor(() => expect(mount.querySelector('#workspace-heading')?.textContent?.trim()).toBe(artist.name))
  await vi.waitFor(() => expect(heart(0)?.getAttribute('aria-pressed')).toBe('false'))
  await router.push({ name: 'search', query: { q: artist.name } })
  await vi.waitFor(() => expect(heart(5)?.getAttribute('aria-pressed')).toBe('true'))
  expect(requests()).toBe(beforeReopen)
  expect(invoke).not.toHaveBeenCalledWith('player_recording', expect.anything())
  expect(invoke).not.toHaveBeenCalledWith('search_music', expect.anything())
  expect(invoke).not.toHaveBeenCalledWith('request_external_action', expect.anything())
})

it('can like the downloaded tracks of a Discovery album before their like projection arrives', async () => {
  const artist = { id: '123', name: 'Band', artwork: null }
  const album = { id: '456', title: 'Downloaded album', artist, artwork: null, release_type: 'album' }
  const tracks: DiscoveryTrack[] = Array.from({ length: 8 }, (_, index) => ({
    id: String(900 + index), title: `Track ${index + 1}`, artist, album, duration_ms: 180000, explicit: false,
  }))
  const catalog: DiscoveryResult = { artists: [artist], albums: [album], tracks, partial: false, next_offset: null }
  const fallback = vi.mocked(invoke).getMockImplementation()!
  const canonical = (id: string) => `${recording.recording.id.slice(0, -3)}${id}`
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === 'catalog_discovery') return catalog
    if (command === 'download_list') return tracks.map(track => ({
      recording_id: canonical(track.id), discovery_track_id: track.id, title: track.title,
      duration_ms: track.duration_ms, size_bytes: 4096,
    }))
    if (command === 'discovery_track_states') {
      const { discoveryIds } = args as { discoveryIds: string[] }
      return Object.fromEntries(discoveryIds.map(id => [id, {
        kind: 'known',
        recording: { ...recording.recording, id: canonical(id), ...(Number(id) >= 906 ? { like: { active: false, pending: false, conflict: false } } : {}) },
      }]))
    }
    if (command === 'queue_discovery_like') return canonical((args as { discoveryId: string }).discoveryId)
    return fallback(command, args)
  })

  await signIn()
  await getRouter().push({ name: 'discovery-release', params: { id: album.id }, query: { title: album.title } })
  const heart = (index: number) => mount.querySelector<HTMLButtonElement>(`[data-discovery-track="${900 + index}"] [aria-label="Like Track ${index + 1}"]`)
  await vi.waitFor(() => expect(heart(7)?.getAttribute('aria-pressed')).toBe('false'))
  expect(heart(0)?.getAttribute('aria-pressed')).toBeNull()
  for (let index = 0; index < tracks.length; index++) expect(heart(index)?.disabled).toBe(false)
  heart(0)!.click()
  await vi.waitFor(() => expect(heart(0)?.getAttribute('aria-pressed')).toBe('true'))
  expect(invoke).toHaveBeenCalledWith('queue_discovery_like', { discoveryId: '900' })
  expect(invoke).not.toHaveBeenCalledWith('set_liked', expect.anything())
  expect(invoke).not.toHaveBeenCalledWith('search_music', expect.anything())
  expect(invoke).not.toHaveBeenCalledWith('request_external_action', expect.anything())
})
