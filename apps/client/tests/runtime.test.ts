import { invoke, isTauri } from '@tauri-apps/api/core'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { getNativeRuntime } from '../src/shared/platform'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn(), isTauri: vi.fn() }))

beforeEach(() => vi.resetAllMocks())

describe('native runtime', () => {
  it('does not send an IPC request from the browser preview', async () => {
    vi.mocked(isTauri).mockReturnValue(false)
    await expect(getNativeRuntime()).resolves.toBeNull()
    expect(invoke).not.toHaveBeenCalled()
  })

  it('reads build information with the single native command', async () => {
    vi.mocked(isTauri).mockReturnValue(true)
    const info = { platform: 'windows', architecture: 'x86_64', version: '0.1.0' }
    vi.mocked(invoke).mockResolvedValue(info)
    await expect(getNativeRuntime()).resolves.toEqual(info)
    expect(invoke).toHaveBeenCalledExactlyOnceWith('native_runtime')
  })

  it('reports a stable code if the bridge fails', async () => {
    vi.mocked(isTauri).mockReturnValue(true)
    vi.mocked(invoke).mockRejectedValue(new Error('IPC failure'))
    await expect(getNativeRuntime()).rejects.toThrow('NATIVE_RUNTIME_UNAVAILABLE')
  })
})
