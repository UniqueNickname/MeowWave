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

it('skips disabled download providers, including cached hints and album fallback', async () => {
  const fallback = vi.mocked(invoke).getMockImplementation()!
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === 'catalog_discovery') return catalog
    if (command === 'discovery_artwork') return thumbnail
    if (command === 'music_source_settings') return { policy: {
      playback: { youtube: { enabled: true, priority: 0 } },
      download: { youtube: { enabled: false, priority: 0 }, soundcloud: { enabled: true, priority: 1 } },
    } }
    if (command === 'discovery_source_hint') return { provider: 'youtube', external_id: 'abcdefghijk', title: track.title, duration_ms: 180000 }
    if (command === 'search_music') return []
    return fallback(command, args)
  })
  await search()
  mount.querySelector<HTMLButtonElement>('#catalog-discovery [aria-label="Download Example Song"]')!.click()
  await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith('search_music', expect.objectContaining({ provider: 'soundcloud' })))
  mount.querySelector<HTMLButtonElement>('#open-downloads')!.click()
  await vi.waitFor(() => expect(mount.querySelector('#downloads-panel')?.textContent).toContain(track.title))
  expect(invoke).not.toHaveBeenCalledWith('check_music_source', expect.objectContaining({ provider: 'youtube' }))
  expect(vi.mocked(invoke).mock.calls.filter(([command]) => command === 'search_music').map(([, args]) => (args as { provider: string }).provider)).toEqual(['soundcloud', 'hitmos_fm'])
})

it('tries the saved first download source instead of the playback order or a lower-priority hint', async () => {
  const fallback = vi.mocked(invoke).getMockImplementation()!
  const youtube = { provider: 'youtube', external_id: 'abcdefghijk', title: track.title, channel: artist.name, duration_ms: 180000 }
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === 'catalog_discovery') return catalog
    if (command === 'discovery_artwork') return thumbnail
    if (command === 'music_source_settings') return { policy: {
      playback: { soundcloud: { enabled: true, priority: 0 } },
      download: { youtube: { enabled: true, priority: 0 }, soundcloud: { enabled: true, priority: 1 } },
    } }
    if (command === 'discovery_source_hint') return { ...youtube, provider: 'soundcloud', external_id: '123456' }
    if (command === 'search_music') return [youtube]
    return fallback(command, args)
  })
  await search()
  mount.querySelector<HTMLButtonElement>('#catalog-discovery [aria-label="Download Example Song"]')!.click()
  await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith('request_external_action', expect.objectContaining({
    provider: 'youtube', externalId: youtube.external_id, action: 'download',
  })))
  expect(invoke).not.toHaveBeenCalledWith('check_music_source', expect.objectContaining({ provider: 'soundcloud' }))
  expect(vi.mocked(invoke).mock.calls.filter(([command]) => command === 'search_music').map(([, args]) => (args as { provider: string }).provider)).toEqual(['youtube_music'])
})

it.each([['bandcamp', '42:artist/song'], ['netease', '3402808010']])('dispatches %s from download policy and falls back on a restricted track', async (provider, id) => {
  const fallback = vi.mocked(invoke).getMockImplementation()!
  const candidate = { provider, external_id: id, title: track.title, artists: [artist.name], channel: null, duration_ms: 180000 }
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === 'catalog_discovery') return catalog
    if (command === 'discovery_artwork') return thumbnail
    if (command === 'music_source_settings') return { policy: {
      playback: { [provider]: { enabled: false, priority: null } },
      download: { [provider]: { enabled: true, priority: 0 }, soundcloud: { enabled: true, priority: 1 } },
    } }
    if (command === 'discovery_source_hint') return null
    if (command === 'search_music') return (args as { provider: string }).provider === provider
      ? [candidate] : [{ ...candidate, provider: 'soundcloud', external_id: '123' }]
    if (command === 'match_discovery_candidates') return (args as { tracks: unknown[] }).tracks
    if (command === 'check_music_source') return (args as { provider: string }).provider !== provider
    return fallback(command, args)
  })
  await search()
  mount.querySelector<HTMLButtonElement>('#catalog-discovery [aria-label="Download Example Song"]')!.click()
  await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith('request_external_action', expect.objectContaining({ provider: 'soundcloud' })))
  expect(invoke).toHaveBeenCalledWith('check_music_source', expect.objectContaining({ provider, operation: 'download' }))
  expect(vi.mocked(invoke).mock.calls.filter(([command]) => command === 'search_music').map(([, args]) => (args as { provider: string }).provider)).toEqual([provider, 'soundcloud'])
})

it('resolves a NetEase metadata result by its exact scoped ID', async () => {
  const fallback = vi.mocked(invoke).getMockImplementation()!
  const row = { ...track, id: 'ne-t-3402808010', artist: { ...artist, id: 'ne-b-12' }, album: null }
  const candidate = { provider: 'netease', external_id: '3402808010', title: track.title, artists: [artist.name], duration_ms: 180000 }
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === 'catalog_discovery') return { ...catalog, tracks: [row] }
    if (command === 'discovery_artwork') return thumbnail
    if (command === 'music_source_settings') return { policy: {
      download: { youtube: { enabled: false }, soundcloud: { enabled: false }, hitmos_fm: { enabled: false }, netease: { enabled: true, priority: 0 } },
    } }
    if (command === 'discovery_source_hint') return null
    if (command === 'search_music') return [candidate]
    if (command === 'match_discovery_candidates') return [candidate]
    if (command === 'check_music_source') return true
    return fallback(command, args)
  })
  await search()
  mount.querySelector<HTMLButtonElement>('#catalog-discovery [aria-label="Download Example Song"]')!.click()
  await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith('search_music', expect.objectContaining({ provider: 'netease', query: '3402808010' })))
  await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith('request_external_action', expect.objectContaining({ provider: 'netease', externalId: '3402808010' })))
})
