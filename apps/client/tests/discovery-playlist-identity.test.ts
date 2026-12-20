import type { DiscoveryResult, DiscoveryTrack } from '../src/shared/platform'
import { invoke } from '@tauri-apps/api/core'
import { describe, expect, it, vi } from 'vitest'
import { enter, mount, openTrackMenu, signIn, submit } from './support/authHarness'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn(), isTauri: () => true }))

const artist = { id: '123', name: 'Example Band', artwork: null }
const track: DiscoveryTrack = { id: '789', title: 'Imported song', artist, album: null, duration_ms: 180000, explicit: false }
const catalog: DiscoveryResult = { artists: [artist], albums: [], tracks: [track], partial: false, next_offset: null }
const recording = { id: '00000000-0000-4000-8000-000000000001', title: track.title, artists: [], duration_ms: track.duration_ms, version_kind: 'original' }
const playlist = { id: 'existing', title: 'Desk Mix', revision: 1, item_count: 0 }
const updated = { ...playlist, revision: 2, item_count: 1 }

describe('discovery playlist insertion is independent of audio', () => {
  it.each(['native', 'inventory', 'metadata', 'bandcamp', 'netease'] as const)('uses %s identity without searching for audio', async (mode) => {
    const prefix = mode === 'bandcamp' ? 'bc' : mode === 'netease' ? 'ne' : null
    const track = prefix
      ? { ...catalog.tracks[0], id: `${prefix}-t-789`, artist: { ...artist, id: `${prefix}-b-123` } }
      : catalog.tracks[0]
    const fallback = vi.mocked(invoke).getMockImplementation()!
    let imported = false
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'catalog_discovery') return { ...catalog, artists: [track.artist], tracks: [track] }
      if (command === 'playlist_page') return { items: [playlist], next_cursor: null, cached: false }
      if (command === 'download_list') return mode === 'inventory' ? [{
        recording_id: recording.id, title: track.title, size_bytes: 4096,
        duration_ms: track.duration_ms, discovery_track_id: track.id,
        artist: artist.name,
      }] : []
      if (command === 'download_queue') return []
      if (command === 'player_recording') return mode === 'native' && imported ? recording : null
      if (command === 'discovery_import_recording') return recording
      if (command === 'playlist_insert') return updated
      if (command === 'playlist_items') return { playlist: updated, next_cursor: null, items: [] }
      return fallback(command, args)
    })
    await signIn()
    enter('#catalog-query', track.title)
    submit('#catalog-search')
    if (mode === 'inventory') await vi.waitFor(() => expect(mount.querySelector('[aria-label="Imported song downloaded"]')).not.toBeNull())
    await openTrackMenu(track.title)
    if (mode === 'bandcamp') expect(mount.textContent).toContain('Bandcamp')
    if (mode === 'netease') expect(mount.textContent).toContain('NetEase Cloud Music')
    mount.querySelector<HTMLButtonElement>('[aria-label="Add Imported song to playlist"]')!.click()
    await vi.waitFor(() => expect(mount.querySelector('#playlist-add-track')).not.toBeNull())
    const picker = mount.querySelector('#playlist-add-track')!
    picker.querySelector<HTMLButtonElement>('button[aria-pressed="false"]')!.click()
    await vi.waitFor(() => expect(picker.querySelector('button[aria-pressed="true"]')).not.toBeNull())
    // Simulate native import completing after opening the menu and picker.
    imported = true
    submit('#playlist-add-track')
    await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith('playlist_insert', expect.objectContaining({
      playlistId: playlist.id, input: expect.objectContaining({ action: 'insert', recording_id: recording.id }),
    })))
    expect(invoke).toHaveBeenCalledWith('player_recording', { discoveryId: track.id })
    if (mode === 'metadata' || prefix) expect(invoke).toHaveBeenCalledWith('discovery_import_recording', { providerId: track.id })
    else expect(invoke).not.toHaveBeenCalledWith('discovery_import_recording', expect.anything())
    expect(invoke).not.toHaveBeenCalledWith('search_music', expect.anything())
    expect(invoke).not.toHaveBeenCalledWith('check_music_source', expect.anything())
    expect(invoke).not.toHaveBeenCalledWith('request_external_playlist', expect.anything())
  })
})
