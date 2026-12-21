import type { ListeningCollection } from '../src/shared/platform/listening'
import { describe, expect, it, vi } from 'vitest'
import { effectScope, ref } from 'vue'
import { useCollectionHistory } from '../src/features/recommendations/model/useCollectionHistory'
import { readListeningCollections } from '../src/shared/platform/listening'

vi.mock('../src/shared/platform/listening', () => ({ readListeningCollections: vi.fn() }))

function item(id: string): ListeningCollection {
  return { id, kind: 'playlist', last_played_at: '2026-12-13T00:00:00Z', playlist_title: id }
}

describe('collection history', () => {
  it('shows local history while the server request is still pending', async () => {
    let finish!: (value: Awaited<ReturnType<typeof readListeningCollections>>) => void
    vi.mocked(readListeningCollections).mockImplementation(async (_, __, cacheOnly) => {
      if (cacheOnly) return { items: [item('cached')], has_more: false, cached: true }
      return new Promise(resolve => { finish = resolve })
    })
    const scope = effectScope()
    const history = scope.run(() => useCollectionHistory(() => 'profile', () => 'collections', () => false))!
    try {
      await vi.waitFor(() => expect(history.items.value).toEqual([item('cached')]))
      expect(history.loading.value).toBe(true)
      finish({ items: [item('fresh')], has_more: false })
      await vi.waitFor(() => expect(history.items.value).toEqual([item('fresh')]))
      expect(history.cached.value).toBe(false)
    } finally {
      scope.stop()
    }
  })

  it('keeps pages in server order and deduplicates collection identities', async () => {
    vi.mocked(readListeningCollections).mockImplementation(async (_, cursor, cacheOnly) => {
      if (cacheOnly) return { items: [], has_more: false }
      return cursor ? { items: [item('a'), item('b')], has_more: false } : { items: [item('a')], has_more: true, next_cursor: 'next' }
    })
    const scope = effectScope()
    const history = scope.run(() => useCollectionHistory(() => 'profile', () => 'collections', () => false))!
    try {
      await vi.waitFor(() => {
        expect(history.items.value).toEqual([item('a')])
        expect(history.loading.value).toBe(false)
      })
      await history.load()
      expect(history.items.value).toEqual([item('a'), item('b')])
      expect(history.cursor.value).toBeUndefined()
    } finally {
      scope.stop()
    }
  })

  it('stops a repeated cursor while retaining the loaded collections', async () => {
    const read = vi.mocked(readListeningCollections)
    read.mockClear()
    read.mockImplementation(async (_, cursor, cacheOnly) => {
      if (cacheOnly) return { items: [], has_more: false }
      return { items: [item(cursor ? 'b' : 'a')], has_more: true, next_cursor: 'repeat' }
    })
    const scope = effectScope()
    const history = scope.run(() => useCollectionHistory(() => 'profile', () => 'collections', () => false, () => true))!
    try {
      await vi.waitFor(() => expect(history.failed.value).toBe(true))
      expect(history.items.value).toEqual([item('a'), item('b')])
      expect(read.mock.calls.filter(([, cursor]) => cursor === 'repeat')).toHaveLength(1)
    } finally {
      scope.stop()
    }
  })

  it('automatically reads any remaining cached pages without re-contacting the server', async () => {
    const read = vi.mocked(readListeningCollections)
    read.mockClear()
    read.mockImplementation(async (_, cursor, cacheOnly) => {
      if (cursor && !cacheOnly) throw new Error('Tried to read a cached cursor over the network')
      if (cursor === 'missing') throw new Error('Uncached page')
      if (cursor === 'cached') return { items: [item('b')], has_more: true, next_cursor: 'missing', cached: true }
      return { items: [item('a')], has_more: true, next_cursor: 'cached', cached: true }
    })
    const scope = effectScope()
    const history = scope.run(() => useCollectionHistory(() => 'profile', () => 'frequent', () => false, () => true))!
    try {
      await vi.waitFor(() => {
        expect(history.items.value).toEqual([item('a'), item('b')])
        expect(history.loading.value).toBe(false)
      })
      expect(history.cached.value).toBe(true)
      expect(history.failed.value).toBe(false)
      expect(read).toHaveBeenCalledWith('frequent', 'cached', true)
      expect(read).toHaveBeenCalledWith('frequent', 'missing', true)
    } finally {
      scope.stop()
    }
  })

  it('discards late history from the previous account', async () => {
    let finish!: (value: Awaited<ReturnType<typeof readListeningCollections>>) => void
    let onlineCalls = 0
    vi.mocked(readListeningCollections).mockImplementation(async (_, __, cacheOnly) => {
      if (cacheOnly) return { items: [], has_more: false }
      if (++onlineCalls === 1) return new Promise(resolve => { finish = resolve })
      return { items: [item('new')], has_more: false }
    })
    const profile = ref('old')
    const scope = effectScope()
    const history = scope.run(() => useCollectionHistory(() => profile.value, () => 'frequent', () => false))!
    try {
      await vi.waitFor(() => expect(onlineCalls).toBe(1))
      profile.value = 'new'
      await vi.waitFor(() => expect(history.items.value).toEqual([item('new')]))
      finish({ items: [item('old')], has_more: false })
      await Promise.resolve()
      expect(history.items.value).toEqual([item('new')])
    } finally {
      scope.stop()
    }
  })
})
