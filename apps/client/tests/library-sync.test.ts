import { invoke } from '@tauri-apps/api/core'
import { describe, expect, it, vi } from 'vitest'
import { mount, signIn } from './support/authHarness'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn(), isTauri: () => true }))

describe('library sync', () => {
  it('resumes library updates and honors Retry-After across online events', async () => {
    const fallback = vi.mocked(invoke).getMockImplementation()!
    const operations: unknown[] = []
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'sync_snapshot') {
        operations.push(args)
        if (operations.length === 1) return Promise.reject(Object.assign(new Error('Rate limited'), {
          code: 'RATE_LIMIT_EXCEEDED', retry_after_seconds: 10,
        }))
        return null
      }
      return fallback(command, args)
    })
    await signIn()
    vi.useFakeTimers()
    try {
      window.dispatchEvent(new Event('online'))
      await vi.advanceTimersByTimeAsync(0)
      expect(operations).toHaveLength(1)
      window.dispatchEvent(new Event('online'))
      await vi.advanceTimersByTimeAsync(9999)
      expect(operations).toHaveLength(1)
      await vi.advanceTimersByTimeAsync(1)
      expect(operations).toHaveLength(2)
      expect(operations[1]).toEqual(operations[0])
    } finally {
      vi.useRealTimers()
    }
  })

  it('backs off after transient errors and stops retries at sign-out', async () => {
    const fallback = vi.mocked(invoke).getMockImplementation()!
    const operations: unknown[] = []
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'sync_snapshot') {
        operations.push(args)
        return Promise.reject(Object.assign(new Error('Server unreachable'), { code: 'SERVER_UNREACHABLE' }))
      }
      return fallback(command, args)
    })
    await signIn()
    mount.querySelector<HTMLButtonElement>('#open-account')!.click()
    await vi.waitFor(() => expect(mount.querySelector('#auth-signout')).not.toBeNull())
    vi.useFakeTimers()
    const random = vi.spyOn(Math, 'random').mockReturnValue(0.5)
    try {
      window.dispatchEvent(new Event('online'))
      await vi.advanceTimersByTimeAsync(999)
      expect(operations).toHaveLength(1)
      await vi.advanceTimersByTimeAsync(1)
      expect(operations).toHaveLength(2)
      await vi.advanceTimersByTimeAsync(1999)
      expect(operations).toHaveLength(2)
      await vi.advanceTimersByTimeAsync(1)
      expect(operations).toHaveLength(3)
      mount.querySelector<HTMLButtonElement>('#auth-signout')!.click()
      await vi.advanceTimersByTimeAsync(60_000)
      expect(operations).toHaveLength(3)
    } finally {
      random.mockRestore()
      vi.useRealTimers()
    }
  })

  it('retries a failed snapshot with the same operation ID', async () => {
    const fallback = vi.mocked(invoke).getMockImplementation()!
    let attempts = 0
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'sync_snapshot') {
        if (++attempts === 1) throw new Error('Connection interrupted')
        return null
      }
      return fallback(command, args)
    })
    await signIn()
    mount.querySelector<HTMLButtonElement>('#open-account')!.click()
    const button = () => mount.querySelector<HTMLButtonElement>('#sync-snapshot')
    await vi.waitFor(() => expect(button()).not.toBeNull())
    button()!.click()
    await vi.waitFor(() => expect(mount.querySelector('[role=alert]')?.textContent).toContain('Could not update'))
    button()!.click()
    await vi.waitFor(() => expect(mount.textContent).toContain('Local library updated'))
    const calls = vi.mocked(invoke).mock.calls.filter(([name]) => name === 'sync_snapshot')
    expect(calls).toHaveLength(2)
    expect(calls[0]).toEqual(calls[1])
  })
})
