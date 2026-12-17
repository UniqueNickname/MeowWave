import { describe, expect, it, vi } from 'vitest'
import { CollectionCache, createCollectionReadPool, createRequestScope, readLocalSnapshot, walkPages } from '../src/shared/collections'

describe('collection primitives', () => {
  it('evicts the least recently used snapshot and enforces both item and byte budgets', () => {
    const cache = new CollectionCache<string, { items: number; bytes: number }>(value => value, { entries: 3, items: 6, bytes: 50 })
    const latest = { items: 2, bytes: 20 }
    cache.set('a', latest)
    cache.set('b', { items: 1, bytes: 20 })
    expect(cache.get('a')).toBe(latest)
    cache.set('c', { items: 3, bytes: 25 })
    expect(cache.get('b')).toBeUndefined()
    expect(cache.get('a')).toBe(latest)
    expect(cache.get('c')).toBeDefined()
    expect(cache.set('too-many', { items: 7, bytes: 1 })).toBe(false)
    expect(cache.set('too-large', { items: 1, bytes: 51 })).toBe(false)
    expect(cache.usage()).toEqual({ entries: 2, items: 5, bytes: 45 })
  })

  it('only cancels shared transport after the last subscriber leaves', async () => {
    const pool = createCollectionReadPool(1, 2)
    const first = new AbortController()
    const second = new AbortController()
    let received!: AbortSignal
    let release!: (value: string) => void
    const load = vi.fn((signal: AbortSignal) => {
      received = signal
      return new Promise<string>(resolve => { release = resolve })
    })
    const a = pool.read(load, { key: 'page', signal: first.signal })
    const b = pool.read(load, { key: 'page', signal: second.signal })
    await Promise.resolve()
    first.abort()
    await expect(a).rejects.toBeDefined()
    expect(received.aborted).toBe(false)
    expect(load).toHaveBeenCalledTimes(1)
    release('page')
    await expect(b).resolves.toBe('page')
  })

  it('keeps the IPC capacity occupied until an uninterruptible transport really settles', async () => {
    const pool = createCollectionReadPool(1, 1)
    const first = new AbortController()
    const next = new AbortController()
    let finish!: () => void
    const current = pool.read(() => new Promise<void>(resolve => { finish = resolve }), { signal: first.signal })
    await Promise.resolve()
    first.abort()
    await expect(current).rejects.toBeDefined()
    const secondLoad = vi.fn(async () => 'second')
    const waiting = pool.read(secondLoad, { signal: next.signal })
    expect(pool.usage()).toEqual({ active: 1, waiting: 1 })
    await expect(pool.read(async () => 'too much')).rejects.toThrow('Too many collection reads')
    next.abort()
    await expect(waiting).rejects.toBeDefined()
    expect(secondLoad).not.toHaveBeenCalled()
    expect(pool.usage()).toEqual({ active: 1, waiting: 0 })
    finish()
    await vi.waitFor(() => expect(pool.usage().active).toBe(0))
  })

  it('walks ordered pages, including an initial zero offset', async () => {
    const visited: number[] = []
    await walkPages<number>(0, async (offset) => {
      visited.push(offset)
      return offset < 2 ? offset + 1 : null
    })
    expect(visited).toEqual([0, 1, 2])
  })

  it('rejects repeated cursors and stops before exceeding the page budget', async () => {
    const repeated = vi.fn(async () => 'same')
    await expect(walkPages('same', repeated)).rejects.toThrow('Repeated collection cursor')
    expect(repeated).toHaveBeenCalledTimes(1)
    const next = vi.fn(async (offset: number) => offset + 1)
    await expect(walkPages<number>(0, next, { maxPages: 2 })).rejects.toThrow('Collection page budget exceeded')
    expect(next).toHaveBeenCalledTimes(2)
  })

  it('rejects an expired time budget', async () => {
    await expect(walkPages<number>(0, async () => null, { maxMs: 0 })).rejects.toThrow('Collection time budget exceeded')
  })

  it('times out a stalled page', async () => {
    const never = () => new Promise<null>(() => {})
    await expect(walkPages<number>(0, never, { maxMs: 10 })).rejects.toThrow('Collection time budget exceeded')
  })

  it('invalidates outstanding reads when their route or profile changes', async () => {
    const scope = createRequestScope()
    const token = scope.current()
    const read = vi.fn(async () => {
      scope.invalidate()
      return 'next'
    })
    await expect(walkPages('first', read, { active: () => scope.active(token) })).rejects.toThrow('Collection request cancelled')
    expect(read).toHaveBeenCalledTimes(1)
    expect(scope.active(scope.current())).toBe(true)
  })

  it('ignores unavailable local data and never publishes stale local responses', async () => {
    const active = () => true
    expect(await readLocalSnapshot(async () => { throw new Error('offline') }, active)).toBeUndefined()
    expect(await readLocalSnapshot(async () => 'local', active)).toBe('local')
    expect(await readLocalSnapshot(async () => 'local', () => false)).toBeUndefined()
  })
})
