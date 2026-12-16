import { invoke } from '@tauri-apps/api/core'
import { describe, expect, it, vi } from 'vitest'
import { getRouter, mount, signIn } from './support/authHarness'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn(), isTauri: () => true }))

describe('home navigation', () => {
  it('restores existing station cards instead of loading the home from scratch', async () => {
    const fallback = vi.mocked(invoke).getMockImplementation()!
    const station = { id: 'station', seed_id: 'artist', seed_kind: 'artist', title: 'Cached station', artwork_url: 'https://cdn-images.dzcdn.net/images/artist/cover.jpg' }
    const radioRequests = vi.fn()
    const playlist = { id: 'mix', title: 'Desk Mix', revision: 3, item_count: 0 }
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'recommendation_cached' || command === 'recommendations') {
        const action = (args as { action?: { operation?: string } })?.action
        if (action?.operation === 'radios') {
          radioRequests()
          return { items: [station], has_more: false }
        }
        return { items: [], has_more: false }
      }
      if (command === 'discovery_artwork') return 'data:image/jpeg;base64,/9j/'
      if (command === 'playlist_page') return { items: [playlist], next_cursor: null }
      if (command === 'playlist_items') return { playlist, items: [], next_cursor: null, cached: false }
      return fallback(command, args)
    })
    await signIn()
    await vi.waitFor(() => {
      expect(mount.querySelector('main')?.textContent).toContain(station.title)
      expect(radioRequests).toHaveBeenCalledTimes(2)
    })
    await vi.waitFor(() => expect(mount.querySelector('main img[src="data:image/jpeg;base64,/9j/"]')).not.toBeNull())
    await vi.waitFor(() => expect(mount.querySelector('#local-player')).not.toBeNull())
    const player = mount.querySelector('#local-player')
    const main = mount.querySelector('main')
    const image = mount.querySelector('main img[src="data:image/jpeg;base64,/9j/"]')
    await getRouter().push('/playlist/mix')
    await vi.waitFor(() => expect(mount.querySelector('#workspace-heading')?.textContent).toContain(playlist.title))
    expect(mount.querySelector('main')?.textContent).not.toContain(station.title)
    expect(mount.querySelector('#local-player')).toBe(player)
    expect(mount.querySelector('main')).toBe(main)
    getRouter().back()
    await vi.waitFor(() => expect(mount.querySelector('main img[src="data:image/jpeg;base64,/9j/"]')).toBe(image))
    expect(mount.querySelector('main')?.textContent).toContain(station.title)
    expect(radioRequests).toHaveBeenCalledTimes(2)
    expect(mount.querySelector('#local-player')).toBe(player)
    getRouter().forward()
    await vi.waitFor(() => expect(mount.querySelector('#workspace-heading')?.textContent).toContain(playlist.title))
    expect(mount.querySelector('#local-player')).toBe(player)
    expect(mount.querySelector('main')).toBe(main)
  })
})
