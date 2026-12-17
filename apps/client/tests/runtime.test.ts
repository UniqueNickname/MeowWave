import { invoke, isTauri } from '@tauri-apps/api/core'
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { createPlatformAdapter, getNativeRuntime, platformCapabilities, requirePlatformService } from '../src/shared/platform'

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

describe('platform capability adapter', () => {
  it('preserves the old Windows bridge and treats unknown runtimes as unsupported', () => {
    const build = { architecture: 'x86_64', version: '0.1.0' }
    expect(platformCapabilities({ ...build, platform: 'windows' })).toMatchObject({ playback: true, secure_credentials: true, downloads: true, background_playback: false })
    expect(Object.values(platformCapabilities({ ...build, platform: 'android' })).every(value => !value)).toBe(true)
    expect(() => requirePlatformService(undefined)).toThrow('PLATFORM_FEATURE_UNAVAILABLE')
  })

  it('honors explicit capabilities and shares one runtime read per adapter', async () => {
    const read = vi.fn(async () => ({ platform: 'windows', architecture: 'x86_64', version: '0.1.0', capabilities: { downloads: true, playback: false } }))
    const adapter = createPlatformAdapter(read)
    const [first, second] = await Promise.all([adapter.capabilities(), adapter.capabilities()])
    expect(first).toBe(second)
    expect(first).toMatchObject({ downloads: true, playback: false, secure_credentials: false })
    expect(read).toHaveBeenCalledTimes(1)
  })

  it('rejects a disabled service without invoking the bridge', async () => {
    const unsupported = createPlatformAdapter(async () => ({ platform: 'android', architecture: 'aarch64', version: '0.1.0' }))
    await expect(unsupported.service('playback')).rejects.toThrow('PLATFORM_FEATURE_UNAVAILABLE')
    await expect(unsupported.service('secureCredentials')).rejects.toThrow('PLATFORM_FEATURE_UNAVAILABLE')
    expect(invoke).not.toHaveBeenCalled()
  })

  it('never exposes unbound services advertised by the bridge, including the generic SMTC service', async () => {
    const runtime = async () => ({
      platform: 'windows', architecture: 'x86_64', version: 'test',
      capabilities: { playback: true, media_session: true, storage_access_framework: true, notifications: true, background_tasks: true, background_playback: true },
    })
    const adapter = createPlatformAdapter(runtime)
    await expect(adapter.capabilities()).resolves.toMatchObject({
      playback: true, media_session: false, storage_access_framework: false, notifications: false, background_tasks: false, background_playback: false,
    })
    for (const service of ['mediaSession', 'fileAccess', 'notifications', 'background'] as const) {
      await expect(adapter.service(service)).rejects.toThrow('PLATFORM_FEATURE_UNAVAILABLE')
    }
    const empty = createPlatformAdapter(runtime, {})
    await expect(empty.capabilities()).resolves.toMatchObject({ playback: false })
    await expect(empty.service('playback')).rejects.toThrow('PLATFORM_FEATURE_UNAVAILABLE')
    expect(invoke).not.toHaveBeenCalled()
  })

})
