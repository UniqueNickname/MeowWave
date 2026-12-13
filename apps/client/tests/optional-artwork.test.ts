import { afterEach, describe, expect, it, vi } from 'vitest'
import { retryOptionalArtwork } from '../src/shared/platform/optionalArtwork'

afterEach(() => vi.useRealTimers())

describe('optional artwork retry', () => {
  it('recovers a temporary missing cover without reloading the page', async () => {
    vi.useFakeTimers()
    const load = vi.fn<() => Promise<string | null>>().mockResolvedValueOnce(null).mockResolvedValueOnce('data:image/webp;base64,cover')
    const publish = vi.fn()
    const stop = retryOptionalArtwork(load, publish)
    await vi.advanceTimersByTimeAsync(5_000)
    expect(publish).toHaveBeenCalledExactlyOnceWith('data:image/webp;base64,cover')
    await vi.advanceTimersByTimeAsync(60_000)
    expect(load).toHaveBeenCalledTimes(2)
    stop()
  })

  it('discards a late image after navigation', async () => {
    let resolve!: (image: string) => void
    const publish = vi.fn()
    const stop = retryOptionalArtwork(() => new Promise<string>(done => { resolve = done }), publish)
    stop()
    resolve('data:image/webp;base64,old')
    await Promise.resolve()
    await Promise.resolve()
    expect(publish).not.toHaveBeenCalled()
  })
})
