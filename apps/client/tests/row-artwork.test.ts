import { describe, expect, it, vi } from 'vitest'
import { createArtworkQueue, rowArtworkCache } from '../src/entities/catalog-entry/model/rowArtwork'

describe('row artwork scheduling', () => {
  it('limits concurrent cover requests and discards queued invisible rows', async () => {
    const queue = createArtworkQueue(1)
    let finish!: (value: string) => void
    const first = queue(() => new Promise<string>(resolve => { finish = resolve }), () => true)
    const hidden = vi.fn(async () => 'hidden')
    const second = queue(hidden, () => false)
    const visible = vi.fn(async () => 'visible')
    const third = queue(visible, () => true)
    await Promise.resolve()
    expect(visible).not.toHaveBeenCalled()
    finish('first')
    expect(await first).toBe('first')
    expect(await second).toBeNull()
    expect(await third).toBe('visible')
    expect(hidden).not.toHaveBeenCalled()
  })

  it('reuses successful covers only within the same workspace profile', () => {
    const owner = {}
    const previous = rowArtworkCache(owner, 'a')
    previous.set('cover', 'image')
    expect(rowArtworkCache(owner, 'a').get('cover')).toBe('image')
    const next = rowArtworkCache(owner, 'b')
    expect(next.get('cover')).toBeUndefined()
    previous.set('late', 'old')
    expect(next.get('late')).toBeUndefined()
  })
})
