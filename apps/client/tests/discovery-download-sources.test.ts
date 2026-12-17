import type { DiscoveryResult, DiscoveryTrack } from '../src/shared/platform'
import { invoke } from '@tauri-apps/api/core'
import { expect, it, vi } from 'vitest'
import { enter, mount, signIn, submit } from './support/authHarness'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn(), isTauri: () => true }))

const artist = { id: '123', name: 'Example Band', artwork: null, release_count: 19 }
const cover = 'https://cdn-images.dzcdn.net/images/cover/abc/250x250.jpg'
const thumbnail = 'data:image/jpeg;base64,/9j/'
const album = { id: '456', title: 'Example Album', artist, artwork: cover, release_date: '2021-03-19', release_type: 'album' }
const track: DiscoveryTrack = { id: '789', title: 'Example Song', artist, album, duration_ms: 180000, explicit: false }
const catalog: DiscoveryResult = { artists: [artist], albums: [album], tracks: [track], partial: false, next_offset: null }

async function search() {
  await signIn()
  enter('#catalog-query', artist.name)
  submit('#catalog-search')
  await vi.waitFor(() => expect(mount.querySelector('#catalog-discovery')?.textContent).toContain(track.title))
}

it('waits for the assisted source without searching any disabled download provider', async () => {
  const fallback = vi.mocked(invoke).getMockImplementation()!
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === 'catalog_discovery') return catalog
    if (command === 'discovery_artwork') return thumbnail
    if (command === 'music_source_settings') return { policy: { playback: { youtube: { enabled: true } }, download: {
      youtube: { enabled: false, priority: 1 },
      soundcloud: { enabled: false, priority: 2 },
      hitmos_fm: { enabled: false, priority: 3 },
      spotidownloader: { enabled: true, priority: 0 },
    } }, providers: [{ definition: { id: 'spotidownloader', source: null, windows: ['download'] } }] }
    return fallback(command, args)
  })
  await search()
  const button = '#catalog-discovery [aria-label="Download Example Song"]'
  await vi.waitFor(() => expect(mount.querySelector<HTMLButtonElement>(button)?.disabled).toBe(false))
  mount.querySelector<HTMLButtonElement>(button)!.click()
  mount.querySelector<HTMLButtonElement>('#open-downloads')!.click()
  await vi.waitFor(() => expect(mount.querySelector('#downloads-panel')?.textContent).toContain('SpotiDownloader needs a manual check.'))
  expect(invoke).not.toHaveBeenCalledWith('search_music', expect.anything())
  expect(invoke).not.toHaveBeenCalledWith('request_external_action', expect.anything())
  expect(invoke).not.toHaveBeenCalledWith('download_import_file', expect.anything())
  mount.querySelector<HTMLButtonElement>('#downloads-panel [aria-label="Select audio source"]')!.click()
  await vi.waitFor(() => expect(mount.querySelector('#manual-source-spoti-tab')?.getAttribute('aria-selected')).toBe('true'))
  expect(invoke).not.toHaveBeenCalledWith('download_spotify_reference', expect.objectContaining({ query: expect.any(String) }))
  mount.querySelector<HTMLButtonElement>('#manual-spoti-search')!.click()
  await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith('download_spotify_reference', {
    query: `${artist.name} ${track.title} ${album.title}`,
  }))
})
