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
  it('keeps pages in server order and deduplicates collection identities', async () => {
    vi.mocked(readListeningCollections).mockResolvedValueOnce({ items: [item('a')], has_more: true, next_cursor: 'next' })
      .mockResolvedValueOnce({ items: [item('a'), item('b')], has_more: false })
    const scope = effectScope()
    const history = scope.run(() => useCollectionHistory(() => 'profile', () => 'collections', () => false))!
    try {
      await vi.waitFor(() => expect(history.items.value).toEqual([item('a')]))
      await history.load()
      expect(history.items.value).toEqual([item('a'), item('b')])
      expect(history.cursor.value).toBeUndefined()
    } finally {
      scope.stop()
    }
  })

  it('discards late history from the previous account', async () => {
    let finish!: (value: Awaited<ReturnType<typeof readListeningCollections>>) => void
    vi.mocked(readListeningCollections).mockReturnValueOnce(new Promise(resolve => { finish = resolve }))
      .mockResolvedValueOnce({ items: [item('new')], has_more: false })
    const profile = ref('old')
    const scope = effectScope()
    const history = scope.run(() => useCollectionHistory(() => profile.value, () => 'frequent', () => false))!
    try {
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
