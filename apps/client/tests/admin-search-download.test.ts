import type { DiscoveryResult, DiscoveryTrack, DownloadItem } from '../src/shared/platform'
import { invoke } from '@tauri-apps/api/core'
import { describe, expect, it, vi } from 'vitest'
import { enter, getRouter, mount, openTrackMenu, signIn, submit, user } from './support/authHarness'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn(), isTauri: () => true }))

const artist = { id: '123', name: 'Example Band', artwork: null }
const album = { id: '456', title: 'Example Album', artist, artwork: null, release_date: '2021-03-19', release_type: 'album' }
const track: DiscoveryTrack = { id: '789', title: 'Example Song', artist, album, duration_ms: 180000, explicit: false }
const catalog: DiscoveryResult = { artists: [artist], albums: [album], tracks: [track], partial: false, next_offset: null }
const sourceButton = () => [...mount.querySelectorAll<HTMLButtonElement>('[role="menuitem"]')].find(button => button.textContent?.trim() === 'Select audio source')

async function openSearch(role: 'user' | 'admin', fileSelection: () => string | null = () => 'file-operation', downloads: DownloadItem[] = []) {
  const fallback = vi.mocked(invoke).getMockImplementation()!
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === 'auth_connect') return { ...user, role }
    if (command === 'catalog_discovery') return catalog
    if (command === 'download_list') return downloads
    if (command === 'download_queue') return []
    if (command === 'download_import_file') return fileSelection()
    if (command === 'queue_discovery_download') return `external:youtube:${(args as { youtubeId: string }).youtubeId}`
    if (command === 'request_external_action') return null
    return fallback(command, args)
  })
  await signIn()
  enter('#catalog-query', track.title)
  submit('#catalog-search')
  await vi.waitFor(() => expect(mount.querySelector('#catalog-discovery')?.textContent).toContain(track.title))
  await vi.waitFor(() => expect(mount.querySelector('#catalog-discovery [aria-label="More actions for Example Song"]')).not.toBeNull())
  await openTrackMenu(track.title)
}

async function openManualDialog() {
  await vi.waitFor(() => expect(sourceButton()).toBeDefined())
  sourceButton()!.click()
  await vi.waitFor(() => expect(mount.querySelector('#manual-youtube-url')).not.toBeNull())
}

describe('manual source selection from track menus', () => {
  it('opens the same source dialog on an album page for an administrator', async () => {
    await openSearch('admin')
    await vi.waitFor(() => expect(sourceButton()).toBeDefined())
    const albumAction = [...mount.querySelectorAll<HTMLButtonElement>('[role="menuitem"]')].find(button => /go to album/i.test(button.textContent ?? ''))
    expect(albumAction).toBeDefined()
    albumAction!.click()
    await vi.waitFor(() => expect(getRouter().currentRoute.value.name).toBe('discovery-release'))
    await vi.waitFor(() => expect(mount.querySelector('main [role="menu"]')).toBeNull())
    await openTrackMenu(track.title)
    await openManualDialog()
  })

  it('hides the action for already downloaded discovery tracks', async () => {
    await openSearch('admin', () => null, [{
      recording_id: '98aa7563-af80-46c9-b3c1-8c72dd31bb30',
      title: track.title, size_bytes: 1234, duration_ms: track.duration_ms,
      discovery_track_id: track.id, artist: artist.name, album: album.title,
      discovery_artist_id: artist.id, discovery_album_id: album.id,
    }])
    expect(sourceButton()).toBeUndefined()
  })

  it('does not expose the proactive action to an ordinary user', async () => {
    await openSearch('user')
    expect(sourceButton()).toBeUndefined()
    expect(mount.querySelector('#manual-youtube-url')).toBeNull()
    expect(invoke).not.toHaveBeenCalledWith('download_import_file', expect.anything())
  })

  it('queues an explicit YouTube source with the original discovery identity without searching', async () => {
    await openSearch('admin')
    await openManualDialog()
    expect(mount.querySelector<HTMLInputElement>('#manual-youtube-ignore-duration')?.checked).toBe(false)
    enter('#manual-youtube-url', 'https://youtu.be/abcdefghijk')
    submit('form:has(#manual-youtube-url)')
    await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith('queue_discovery_download', {
      discoveryId: track.id, youtubeId: 'abcdefghijk', ignoreDuration: false,
    }))
    expect(invoke).not.toHaveBeenCalledWith('request_external_action', expect.anything())
    expect(invoke).not.toHaveBeenCalledWith('search_music', expect.anything())
    await vi.waitFor(() => expect(mount.querySelector('#manual-youtube-url')).toBeNull())
  })

  it('queues an explicit VK track locally with the selected recording metadata', async () => {
    await openSearch('admin')
    await openManualDialog()
    enter('#manual-youtube-url', 'https://vk.ru/audio-123_456_ab0123456789cd3456')
    await vi.waitFor(() => expect(mount.querySelector('#manual-youtube-ignore-duration')).toBeNull())
    submit('form:has(#manual-youtube-url)')
    await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith('download_import_file', {
      vkAudioId: '-123_456_ab0123456789cd3456',
      request: { recording_id: null, discovery_id: track.id, title: track.title, artist: artist.name, album: album.title, duration_ms: track.duration_ms },
    }))
    expect(invoke).not.toHaveBeenCalledWith('search_music', expect.anything())
    expect(invoke).not.toHaveBeenCalledWith('request_external_action', expect.anything())
  })

  it('can cancel file selection and then queue a file for the selected recording', async () => {
    const pick = vi.fn<() => string | null>().mockReturnValueOnce(null).mockReturnValueOnce('file-operation')
    await openSearch('admin', pick)
    await openManualDialog()
    mount.querySelector<HTMLButtonElement>('#manual-source-file-tab')!.click()
    await vi.waitFor(() => expect(mount.querySelector('#manual-source-file-tab')?.getAttribute('aria-selected')).toBe('true'))
    const button = () => mount.querySelector<HTMLButtonElement>('#manual-audio-upload button')
    button()!.click()
    await vi.waitFor(() => expect(pick).toHaveBeenCalledTimes(1))
    await vi.waitFor(() => expect(button()?.disabled).toBe(false))
    expect(mount.querySelector('#manual-youtube-url')).not.toBeNull()
    button()!.click()
    await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith('download_import_file', {
      request: { recording_id: null, discovery_id: track.id, title: track.title, artist: artist.name, album: album.title, duration_ms: track.duration_ms },
    }))
    await vi.waitFor(() => expect(mount.querySelector('#manual-youtube-url')).toBeNull())
    expect(pick).toHaveBeenCalledTimes(2)
    expect(invoke).not.toHaveBeenCalledWith('search_music', expect.anything())
  })
})
