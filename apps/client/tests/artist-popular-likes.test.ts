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
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === 'catalog_discovery') return catalog
    if (command === 'player_recording') {
      const { discoveryId } = args as { discoveryId?: string }
      if (!discoveryId || discoveryId === '802') return null
      return { ...recording.recording, like: { active: likedIds.has(discoveryId), pending: false, conflict: false } }
    }
    return fallback(command, args)
  })

  await signIn()
  const router = getRouter()
  const destination = { name: 'discovery-artist', params: { id: artist.id }, query: { title: artist.name } }
  const heart = (index: number) => mount.querySelector(`[data-discovery-track="${800 + index}"] [aria-label="Like Popular ${index + 1}"]`)
  await router.push(destination)
  await vi.waitFor(() => expect(heart(0)?.getAttribute('aria-pressed')).toBe('true'))
  expect(heart(1)?.getAttribute('aria-pressed')).toBe('false')
  expect(heart(2)?.getAttribute('aria-pressed')).toBe('false')
  expect(heart(0)?.querySelector('svg')?.getAttribute('fill')).toBe('currentColor')
  mount.querySelector<HTMLButtonElement>('#artist-popular-toggle')!.click()
  await vi.waitFor(() => expect(heart(5)?.getAttribute('aria-pressed')).toBe('true'))

  likedIds.delete('800')
  await router.push({ name: 'discovery-release', params: { id: album.id }, query: { title: album.title } })
  await vi.waitFor(() => expect(mount.querySelector('#workspace-heading')?.textContent?.trim()).toBe(album.title))
  await vi.waitFor(() => expect(heart(5)?.getAttribute('aria-pressed')).toBe('true'))
  expect(heart(0)?.getAttribute('aria-pressed')).toBe('false')
  expect(heart(1)?.getAttribute('aria-pressed')).toBe('false')
  expect(heart(5)?.querySelector('svg')?.getAttribute('fill')).toBe('currentColor')

  await router.push(destination)
  await vi.waitFor(() => expect(mount.querySelector('#workspace-heading')?.textContent?.trim()).toBe(artist.name))
  await vi.waitFor(() => expect(heart(0)?.getAttribute('aria-pressed')).toBe('false'))
  expect(invoke).not.toHaveBeenCalledWith('search_music', expect.anything())
  expect(invoke).not.toHaveBeenCalledWith('request_external_action', expect.anything())
})
