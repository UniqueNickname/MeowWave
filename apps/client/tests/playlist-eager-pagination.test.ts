import type { PlaylistCollection } from '../src/pages/workspace/model/playlistCollection'
import type { PlaylistItem } from '../src/shared/platform'
import { afterEach, describe, expect, it, vi } from 'vitest'
import { createApp, h, ref, shallowRef } from 'vue'
import { usePlaylistContents } from '../src/pages/workspace/model/usePlaylistContents'
import { CollectionCache, collectionWeight } from '../src/shared/collections'
import { readPlaylistItems } from '../src/shared/platform'

vi.mock('../src/shared/platform', () => ({
  readPlaylistItems: vi.fn(),
  isSessionInvalidated: () => false,
  requiresProfileRefresh: () => false,
}))

function cache() {
  return new CollectionCache<string, PlaylistCollection>(value => collectionWeight(value, value.items.length))
}

function page(id: string, offset: number, total = 41, prefix = id, cached = false): PlaylistCollection {
  const items = Array.from({ length: Math.min(20, total - offset) }, (_, index) => {
    const position = offset + index
    return { id: `${prefix}-${position}`, recording_id: `${prefix}-${position}`, position } as PlaylistItem
  })
  return {
    playlist: { id, title: id, revision: 1, item_count: total },
    items, next_cursor: offset + items.length < total ? String(offset + items.length) : null, cached,
  }
}

function deferred<T>() {
  let resolve!: (value: T) => void
  const promise = new Promise<T>(done => { resolve = done })
  return { promise, resolve }
}

let app: ReturnType<typeof createApp> | undefined
function mountContents(initial = 'list', initiallyEditing = false) {
  const id = ref(initial)
  const owner = shallowRef(cache())
  const editing = ref(initiallyEditing)
  let state!: ReturnType<typeof usePlaylistContents>
  app = createApp({
    setup() {
      state = usePlaylistContents({
        id: () => id.value, cache: () => owner.value, revision: () => 0,
        playlistRevision: () => 0, editing: () => editing.value,
        refreshed: () => {}, expired: () => {},
      })
      return () => h('ol', state.visibleItems.value.map(item => h('li', { key: item.id }, item.id)))
    },
  })
  app.mount(document.createElement('div'))
  return { state, id, owner, editing }
}

afterEach(() => {
  app?.unmount()
  app = undefined
  vi.restoreAllMocks()
  vi.resetAllMocks()
})

describe('playlist eager pagination', () => {
  it('publishes the first page before the next arrives and reads all pages once in order', async () => {
    const next = deferred<PlaylistCollection>()
    const last = deferred<PlaylistCollection>()
    vi.mocked(readPlaylistItems).mockImplementation(async (id, _version, cursor, localOnly) => {
      if (localOnly) throw new Error('no local snapshot')
      return cursor === '20' ? next.promise : cursor === '40' ? last.promise : page(id, 0)
    })
    const { state } = mountContents()
    await vi.waitFor(() => expect(state.loadingMore.value).toBe(true))
    expect(state.visibleItems.value.map(item => item.id)).toEqual(page('list', 0).items.map(item => item.id))
    state.loadMore() // competing read must not duplicate the active cursor
    next.resolve(page('list', 20))
    await vi.waitFor(() => expect(readPlaylistItems).toHaveBeenCalledWith('list', 1, '40', false, expect.any(AbortSignal)))
    expect(state.visibleItems.value).toHaveLength(40)
    last.resolve(page('list', 40))
    await vi.waitFor(() => expect(state.visibleItems.value).toHaveLength(41))
    expect(state.hasMore.value).toBe(false)
    expect(vi.mocked(readPlaylistItems).mock.calls.filter(call => call[2]).map(call => call[2])).toEqual(['20', '40'])
  })

  it('lets explicit playback join the active page without requesting a duplicate cursor', async () => {
    const next = deferred<PlaylistCollection>()
    vi.mocked(readPlaylistItems).mockImplementation(async (id, _version, cursor, localOnly) => {
      if (localOnly) throw new Error('no local snapshot')
      return cursor === '20' ? next.promise : page(id, Number(cursor ?? 0))
    })
    const { state } = mountContents()
    await vi.waitFor(() => expect(state.loadingMore.value).toBe(true))
    const complete = state.completeItems()
    next.resolve(page('list', 20))
    expect(await complete).toHaveLength(41)
    await vi.waitFor(() => expect(state.visibleItems.value).toHaveLength(41))
    expect(vi.mocked(readPlaylistItems).mock.calls.filter(call => call[2]).map(call => call[2])).toEqual(['20', '40'])
  })

  it('keeps already published rows on failure and waits for explicit retry', async () => {
    let fail = true
    vi.mocked(readPlaylistItems).mockImplementation(async (id, _version, cursor, localOnly) => {
      if (localOnly || (cursor === '20' && fail)) throw new Error('unavailable')
      return page(id, Number(cursor ?? 0))
    })
    const { state } = mountContents()
    await vi.waitFor(() => expect(state.error.value).toBe('playlistLoadError'))
    expect(state.visibleItems.value).toHaveLength(20)
    const calls = vi.mocked(readPlaylistItems).mock.calls.length
    await new Promise(resolve => setTimeout(resolve, 30))
    expect(readPlaylistItems).toHaveBeenCalledTimes(calls)
    fail = false
    await state.load()
    await vi.waitFor(() => expect(state.visibleItems.value).toHaveLength(41))
    expect(state.error.value).toBeUndefined()
  })

  it('aborts an old continuation on profile changes and never writes it to the new cache', async () => {
    const old = deferred<PlaylistCollection>()
    let profile = 'old'
    let signal: AbortSignal | undefined
    vi.mocked(readPlaylistItems).mockImplementation(async (id, _version, cursor, localOnly, requestSignal) => {
      if (localOnly) throw new Error('no local snapshot')
      if (profile === 'old' && cursor === '20') {
        signal = requestSignal
        return old.promise
      }
      return page(id, Number(cursor ?? 0), profile === 'old' ? 41 : 1, profile)
    })
    const { state, owner } = mountContents()
    await vi.waitFor(() => expect(signal).toBeDefined())
    profile = 'new'
    owner.value = cache()
    await vi.waitFor(() => expect(state.visibleItems.value.map(item => item.id)).toEqual(['new-0']))
    expect(signal?.aborted).toBe(true)
    old.resolve(page('list', 20, 41, 'old'))
    await old.promise
    await new Promise(resolve => setTimeout(resolve, 20))
    expect(state.visibleItems.value.map(item => item.id)).toEqual(['new-0'])
    expect(owner.value.get('list')?.items.map(item => item.id)).toEqual(['new-0'])
  })

  it('continues offline from the local snapshot only after editing stops', async () => {
    vi.spyOn(navigator, 'onLine', 'get').mockReturnValue(false)
    vi.mocked(readPlaylistItems).mockImplementation(async (id, _version, cursor, localOnly) =>
      page(id, Number(cursor ?? 0), 41, id, Boolean(localOnly)))
    const { state, editing } = mountContents('list', true)
    await vi.waitFor(() => expect(state.visibleItems.value).toHaveLength(20))
    expect(readPlaylistItems).toHaveBeenCalledTimes(1)
    editing.value = false
    await vi.waitFor(() => expect(state.visibleItems.value).toHaveLength(41))
    expect(vi.mocked(readPlaylistItems).mock.calls.map(call => call[3])).toEqual([true, true, true])
  })
})
