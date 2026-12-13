import type { DiscoveryResult } from '../src/shared/platform'
import { invoke } from '@tauri-apps/api/core'
import { expect, it, vi } from 'vitest'
import { getRouter, mount, signIn } from './support/authHarness'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn(), isTauri: () => true }))

it('does not resolve audio while a visible artist or album is idle', async () => {
  const artist = { id: '123', name: 'Band', artwork: null }
  const album = { id: '456', title: 'Album', artist, artwork: null, release_type: 'album' }
  const track = { id: '789', title: 'Song', artist, album, duration_ms: 180000, explicit: false, contributors: [artist] }
  const catalog: DiscoveryResult = { artists: [artist], albums: [album], tracks: [track], partial: false, next_offset: null }
  const fallback = vi.mocked(invoke).getMockImplementation()!
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === 'catalog_discovery') return catalog
    return fallback(command, args)
  })

  class VisibleObserver {
    constructor(private callback: IntersectionObserverCallback) {}
    observe(target: Element) {
      if ((target as HTMLElement).dataset.discoveryTrack) {
        queueMicrotask(() => this.callback([{ target, isIntersecting: true, intersectionRatio: 1 } as IntersectionObserverEntry], this as unknown as IntersectionObserver))
      }
    }

    unobserve() {}
    disconnect() {}
  }
  vi.stubGlobal('IntersectionObserver', VisibleObserver)
  try {
    await signIn()
    const router = getRouter()
    for (const [name, id, title] of [
      ['discovery-artist', artist.id, artist.name],
      ['discovery-release', album.id, album.title],
    ] as const) {
      await router.push({ name, params: { id }, query: { title } })
      await vi.waitFor(() => expect(mount.querySelector('#workspace-heading')?.textContent?.trim()).toBe(title))
      await vi.waitFor(() => expect(mount.querySelector('[data-discovery-track="789"]')).not.toBeNull())
      await new Promise(resolve => setTimeout(resolve, 2800))
      expect(invoke).not.toHaveBeenCalledWith('search_music', expect.anything())
      expect(invoke).not.toHaveBeenCalledWith('check_music_source', expect.anything())
      expect(invoke).not.toHaveBeenCalledWith('audio_prefetch_catalog_source', expect.anything())
    }
  } finally {
    vi.unstubAllGlobals()
  }
}, 15000)
