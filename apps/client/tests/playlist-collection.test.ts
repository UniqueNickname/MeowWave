import type { Playlist, PlaylistItem } from '../src/shared/platform'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { extendPlaylistWindow, playlistDuration, playlistPlayback, readCompletePlaylistItems, readPlaylistCollection, readPlaylistWindow } from '../src/pages/workspace/model/playlistCollection'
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

  it('fetches 50, then 50 more on demand and walks the remaining 741 only for a complete action', async () => {
    const total = 841
    const card = { ...playlist, item_count: total }
    vi.mocked(readPlaylistItems).mockImplementation(async (_id, _version, cursor, localOnly) => {
      const offset = Number(cursor ?? 0)
      return { playlist: card, items: Array.from({ length: Math.min(50, total - offset) }, (_, index) => item(String(offset + index))),
        next_cursor: offset + 50 < total ? String(offset + 50) : null, cached: Boolean(localOnly) }
    })
    const first = await readPlaylistWindow('list', 50, () => true, true)
    expect(first.items).toHaveLength(50)
    expect(first.next_cursor).toBe('50')
    expect(readPlaylistItems).toHaveBeenCalledTimes(1)
    const second = await extendPlaylistWindow(first, 100, () => true)
    expect(second.items).toHaveLength(100)
    expect(second.next_cursor).toBe('100')
    expect(readPlaylistItems).toHaveBeenCalledTimes(2)
    const full = await extendPlaylistWindow(second, Infinity, () => true)
    expect(full.next_cursor).toBeNull()
    expect(full.items.map(row => row.id)).toEqual(Array.from({ length: total }, (_, index) => String(index)))
    expect(readPlaylistItems).toHaveBeenCalledTimes(17)
    expect(readPlaylistItems).toHaveBeenNthCalledWith(17, 'list', 3, '800', true, expect.any(AbortSignal))
  })

  it('rejects duplicate positions, source changes and aborted continuations without publishing a partial queue', async () => {
    const first = { playlist, items: [item('a')], next_cursor: 'next', cached: true }
    vi.mocked(readPlaylistItems).mockResolvedValueOnce({ playlist, items: [item('b')], next_cursor: null, cached: false })
    await expect(extendPlaylistWindow(first, Infinity, () => true)).rejects.toThrow('Playlist changed')
    vi.mocked(readPlaylistItems).mockResolvedValueOnce({ playlist, items: [item('a')], next_cursor: null, cached: true })
    await expect(extendPlaylistWindow(first, Infinity, () => true)).rejects.toThrow('Incomplete playlist')
    const controller = new AbortController()
    vi.mocked(readPlaylistItems).mockImplementationOnce(async () => {
      controller.abort()
      return { playlist, items: [item('b')], next_cursor: null, cached: true }
    })
    await expect(extendPlaylistWindow(first, Infinity, () => true, { signal: controller.signal })).rejects.toThrow()
    expect(first.items.map(row => row.id)).toEqual(['a'])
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
