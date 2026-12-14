import { expect, it, vi } from 'vitest'
import { beginForegroundPlayback, waitForForegroundPlayback } from '../src/shared/platform/playbackPriority'

it('waits for all overlapping foreground requests without losing a background operation', async () => {
  const first = beginForegroundPlayback()
  const second = beginForegroundPlayback()
  const work = vi.fn()
  try {
    const pending = waitForForegroundPlayback(() => true).then(current => { if (current) work() })
    await Promise.resolve()
    expect(work).not.toHaveBeenCalled()
    first()
    await Promise.resolve()
    expect(work).not.toHaveBeenCalled()
    second()
    await pending
    expect(work).toHaveBeenCalledTimes(1)
  } finally {
    first()
    second()
  }
})

it('does not resume obsolete import requests after playback preparation', async () => {
  const release = beginForegroundPlayback()
  let current = true
  const pending = waitForForegroundPlayback(() => current)
  current = false
  release()
  expect(await pending).toBe(false)
  expect(await waitForForegroundPlayback(() => true)).toBe(true)
})
