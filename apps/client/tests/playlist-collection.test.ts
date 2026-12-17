import type { Playlist, PlaylistItem } from '../src/shared/platform'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { playlistDuration, playlistPlayback, readCompletePlaylistItems, readPlaylistCollection } from '../src/pages/workspace/model/playlistCollection'
import { readPlaylistItems } from '../src/shared/platform'

vi.mock('../src/shared/platform', () => ({ readPlaylistItems: vi.fn() }))

const playlist = { id: 'list', revision: 3, item_count: 2 } as Playlist
const item = (id: string, duration_ms?: number): PlaylistItem => ({
  id, recording_id: id, position: 0, recording: { id, title: id, version_kind: 'unknown', artists: [], duration_ms },
}) as PlaylistItem

describe('complete playlist collection', () => {
  beforeEach(() => vi.resetAllMocks())

  it('includes all pages in the collection duration', async () => {
    vi.mocked(readPlaylistItems).mockResolvedValue({ playlist, items: [item('b', 120000)], next_cursor: null, cached: false })
    const items = await readCompletePlaylistItems('list', 3, [item('a', 60000)], 'next')
    expect(readPlaylistItems).toHaveBeenCalledExactlyOnceWith('list', 3, 'next', false, expect.any(AbortSignal))
    expect(playlistDuration(items, 2)).toBe(180000)
    expect(playlistDuration(items, 3)).toBeUndefined()
    expect(playlistDuration([item('a')], 1)).toBeUndefined()
  })

  it('loads more than ten positions without an extra user action', async () => {
    vi.mocked(readPlaylistItems).mockResolvedValueOnce({
      playlist: { ...playlist, item_count: 23 }, items: Array.from({ length: 10 }, (_, index) => item(String(index + 10))), next_cursor: 'last', cached: false,
    }).mockResolvedValueOnce({
      playlist: { ...playlist, item_count: 23 }, items: [item('20'), item('21'), item('22')], next_cursor: null, cached: false,
    })
    const initial = Array.from({ length: 10 }, (_, index) => item(String(index)))
    const items = await readCompletePlaylistItems('list', 3, initial, 'second')
    expect(items.map(row => row.id)).toEqual(Array.from({ length: 23 }, (_, index) => String(index)))
  })

  it('reads every local page without falling back to HTTP and rejects an incomplete snapshot', async () => {
    vi.mocked(readPlaylistItems).mockResolvedValueOnce({
      playlist, items: [item('a')], next_cursor: 'local-next', cached: true,
    }).mockResolvedValueOnce({
      playlist, items: [item('b')], next_cursor: null, cached: true,
    })
    const collection = await readPlaylistCollection('list', () => true, true)
    expect(collection.items.map(row => row.id)).toEqual(['a', 'b'])
    expect(readPlaylistItems).toHaveBeenNthCalledWith(1, 'list', null, null, true, expect.any(AbortSignal))
    expect(readPlaylistItems).toHaveBeenNthCalledWith(2, 'list', 3, 'local-next', true, expect.any(AbortSignal))
    vi.mocked(readPlaylistItems).mockResolvedValue({
      playlist, items: [item('a')], next_cursor: null, cached: true,
    })
    await expect(readPlaylistCollection('list', () => true, true)).rejects.toThrow('Incomplete local playlist')
  })

  it('rejects cancelled and incomplete remote collections instead of publishing them', async () => {
    let active = true
    vi.mocked(readPlaylistItems).mockResolvedValueOnce({ playlist, items: [item('a')], next_cursor: 'next', cached: false })
      .mockImplementationOnce(async () => {
        active = false
        return { playlist, items: [item('b')], next_cursor: null, cached: false }
      })
    await expect(readPlaylistCollection('list', () => active)).rejects.toThrow('Collection request cancelled')
    vi.mocked(readPlaylistItems).mockResolvedValue({ playlist, items: [item('a')], next_cursor: null, cached: false })
    await expect(readPlaylistCollection('list', () => true)).rejects.toThrow('Incomplete playlist')
    vi.mocked(readPlaylistItems).mockResolvedValue({ playlist, items: [item('a'), item('a')], next_cursor: null, cached: false })
    await expect(readPlaylistCollection('list', () => true)).rejects.toThrow('Incomplete playlist')
  })

  it('retains every position in a large playlist including repeated recordings', async () => {
    const total = 8000
    const perPage = 50
    const card = { ...playlist, item_count: total }
    vi.mocked(readPlaylistItems).mockImplementation(async (_id, _revision, cursor) => {
      const offset = Number(cursor ?? 0)
      return {
        playlist: card,
        items: Array.from({ length: perPage }, (_, index) => ({ ...item(String(offset + index)), recording_id: 'same' })),
        next_cursor: offset + perPage < total ? String(offset + perPage) : null,
        cached: false,
      }
    })
    const result = await readPlaylistCollection('list', () => true)
    expect(result.items.map(row => row.id)).toEqual(Array.from({ length: total }, (_, index) => String(index)))
    expect(playlistPlayback(result.items, '7999')?.index).toBe(7999)
    expect(readPlaylistItems).toHaveBeenCalledTimes(total / perPage)
  })

  it('rejects a playlist beyond the action budget without presenting a truncated queue', async () => {
    vi.mocked(readPlaylistItems).mockResolvedValueOnce({
      playlist: { ...playlist, item_count: 50_001 },
      items: [item('first')], next_cursor: 'next', cached: false,
    })
    await expect(readPlaylistCollection('list', () => true)).rejects.toThrow('Collection item budget exceeded')
    expect(readPlaylistItems).toHaveBeenCalledTimes(1)
  })

  it('starts on the selected item in the complete queue, skipping unavailable recordings', () => {
    const unavailable = { id: 'missing', recording_id: 'missing', position: 0 } as PlaylistItem
    const items = [unavailable, item('a'), item('b'), item('c')]
    const result = playlistPlayback(items, 'b')
    expect(result?.tracks.map(track => track.recording.id)).toEqual(['a', 'b', 'c'])
    expect(result?.index).toBe(1)
    expect(playlistPlayback(items, 'missing')).toBeUndefined()
    expect(playlistPlayback(items, 'deleted')).toBeUndefined()
  })

  it('rejects a changed revision and repeated cursors', async () => {
    vi.mocked(readPlaylistItems).mockResolvedValue({ playlist: { ...playlist, revision: 4 }, items: [], next_cursor: null, cached: false })
    await expect(readCompletePlaylistItems('list', 3, [], 'next')).rejects.toThrow('Playlist changed')
    vi.mocked(readPlaylistItems).mockResolvedValue({ playlist, items: [], next_cursor: 'next', cached: false })
    await expect(readCompletePlaylistItems('list', 3, [], 'next')).rejects.toThrow('Repeated playlist cursor')
  })
})
