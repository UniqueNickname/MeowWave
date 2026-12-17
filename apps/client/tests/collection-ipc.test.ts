import { invoke } from '@tauri-apps/api/core'
import { describe, expect, it, vi } from 'vitest'
import { invokeCollectionRead } from '../src/shared/platform/collectionRead'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn() }))

describe('collection IPC cancellation', () => {
  it('signals only the explicitly cancelled read and waits for its transport reply', async () => {
    let settled = false
    let finish!: (value: string) => void
    const pending = new Promise<string>(resolve => { finish = resolve })
    vi.mocked(invoke).mockImplementation((cmd) => cmd === 'catalog_page' ? pending : Promise.resolve(undefined))
    const controller = new AbortController()
    const first = invokeCollectionRead('catalog_page', { cursor: null }, controller.signal)
      .then((value) => { settled = true; return value })
    const args = vi.mocked(invoke).mock.calls[0]?.[1] as { requestId: string }
    expect(args.requestId).toEqual(expect.any(String))
    controller.abort()
    expect(invoke).toHaveBeenCalledWith('collection_cancel_read', { requestId: args.requestId })
    await Promise.resolve()
    expect(settled).toBe(false)
    finish('reply')
    await expect(first).resolves.toBe('reply')
  })
})
