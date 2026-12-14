import { invoke } from '@tauri-apps/api/core'
import { describe, expect, it, vi } from 'vitest'
import { spotifyItems, yandexItems } from '../src/features/import-collection'
import { confirmImport, connectYandex, previewImport, readSpotifyPlaylist, readYandexSaved } from '../src/shared/platform'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn(), isTauri: vi.fn(() => false) }))

describe('remote collection import', () => {
  it('preserves metadata and stable provider identity across collections', () => {
    const track = { provider_ref: 'yandex:123', title: 'Песня', artists: ['А', 'Б'], duration_ms: 123000, available: true }
    const rows = yandexItems([track, track], 'account:likes')
    expect(rows[0]).toMatchObject({ provider_ref: 'yandex:123', title: 'Песня', artists: ['А', 'Б'], duration_ms: 123000 })
    expect(rows[0]?.line_id).not.toBe(rows[1]?.line_id)
    expect(yandexItems([track, track], 'account:likes')).toEqual(rows)
    expect(yandexItems([track], 'account:playlist')[0]?.line_id).not.toBe(rows[0]?.line_id)
  })

  it('maps Spotify snapshots into the same import pipeline with stable row identities', async () => {
    const track = { provider_ref: 'spotify:track:0123456789ABCDEFGHIJKL', title: '街の記憶', artists: ['A', 'B'], duration_ms: 123000, album: 'Album' }
    const snapshot = { id: '37i9dQZEVXcW4CJTImHADC', title: 'Discover Weekly', tracks: [track, track], omitted: 0 }
    const mapped = spotifyItems(snapshot)
    expect(mapped.items[0]).toMatchObject({ provider_ref: track.provider_ref, title: track.title, artists: track.artists, duration_ms: track.duration_ms })
    expect(mapped.items[0]?.line_id).not.toBe(mapped.items[1]?.line_id)
    expect(mapped.sourceAlbums[mapped.items[0]!.line_id]).toBe('Album')
    expect(spotifyItems(snapshot)).toEqual(mapped)
    const url = `https://open.spotify.com/playlist/${snapshot.id}?si=share`
    await readSpotifyPlaylist(url)
    expect(invoke).toHaveBeenLastCalledWith('spotify_playlist', { url })
    await previewImport('spotify', mapped.items)
    expect(invoke).toHaveBeenLastCalledWith('import_preview', { input: { source: 'spotify', items: mapped.items } })
  })

  it('uses native auth and existing preview and confirm commands', async () => {
    await connectYandex('test-token')
    expect(invoke).toHaveBeenLastCalledWith('yandex_music', { action: { kind: 'connect', token: 'test-token', remember: false } })
    await readYandexSaved('albums')
    expect(invoke).toHaveBeenLastCalledWith('yandex_music', { action: { kind: 'saved', collection_kind: 'albums' } })
    const items = [{ line_id: 'a', title: 'Song', artists: ['Artist'], provider_ref: 'yandex:1' }]
    await previewImport('yandex', items)
    expect(invoke).toHaveBeenLastCalledWith('import_preview', { input: { source: 'yandex', items } })
    const input = {
      preview_id: 'preview', operation_id: 'operation', playlist_id: 'playlist',
      title: 'Collection', resolutions: [], skip: [], also_like: false,
    }
    await confirmImport(input)
    expect(invoke).toHaveBeenLastCalledWith('import_confirm', { input })
  })
})
