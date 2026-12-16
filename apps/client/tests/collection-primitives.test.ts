import { describe, expect, it, vi } from 'vitest'
import { createRequestScope, readLocalSnapshot, rememberBounded, walkPages } from '../src/shared/collections'

describe('collection primitives', () => {
  it('evicts the oldest written snapshot and retains the identity of the latest', () => {
    const cache = new Map<string, object>()
    const latest = { revision: 2 }
    rememberBounded(cache, 'a', {}, 2)
    rememberBounded(cache, 'b', {}, 2)
    rememberBounded(cache, 'a', latest, 2)
    rememberBounded(cache, 'c', {}, 2)
    expect([...cache.keys()]).toEqual(['a', 'c'])
    expect(cache.get('a')).toBe(latest)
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
