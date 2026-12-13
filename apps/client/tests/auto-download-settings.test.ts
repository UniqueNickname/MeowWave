import { invoke } from '@tauri-apps/api/core'
import { describe, expect, it, vi } from 'vitest'
import { enter, mount, signIn, submit } from './support/authHarness'

vi.mock('@tauri-apps/api/core', () => ({
  invoke: vi.fn(),
  isTauri: () => true,
  Channel: class { onmessage = vi.fn() },
}))

describe('local download settings', () => {
  it('shows accounted bytes, saves only policy, and preserves unchanged byte limits', async () => {
    const fallback = vi.mocked(invoke).getMockImplementation()!
    let policy = { enabled: true, max_managed_bytes: 5368709120, reserve_free_bytes: 268435456 }
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'auto_download_policy') return { ...policy, used_bytes: 1250000000, storage_directory: 'D:/Music/managed-audio', storage_directory_available: true }
      if (command === 'set_auto_download_policy') {
        policy = (args as { policy: typeof policy }).policy
        return policy
      }
      return fallback(command, args)
    })
    await signIn()
    mount.querySelector<HTMLButtonElement>('#open-settings')!.click()
    await vi.waitFor(() => expect(mount.querySelector('#open-general-settings')).not.toBeNull())
    mount.querySelector<HTMLButtonElement>('#open-general-settings')!.click()
    await vi.waitFor(() => expect(mount.querySelector('#auto-download-enabled')).not.toBeNull())
    const toggle = mount.querySelector<HTMLButtonElement>('#auto-download-enabled')!
    expect(mount.querySelector('#save-auto-download')).toBeNull()
    expect(toggle.getAttribute('aria-checked')).toBe('true')
    expect(mount.textContent).toContain('1.25 of 5.37 GB')
    expect(mount.textContent).toContain('D:/Music/managed-audio')
    toggle.click()
    await vi.waitFor(() => expect(mount.querySelector<HTMLButtonElement>('#save-auto-download')?.disabled).toBe(false))
    submit('#auto-download-heading ~ form')
    await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith('set_auto_download_policy', {
      policy: { enabled: false, max_managed_bytes: 5368709120, reserve_free_bytes: 268435456 },
    }))
    await vi.waitFor(() => expect(mount.querySelector('#save-auto-download')).toBeNull())
    enter('#auto-download-budget', '10')
    await vi.waitFor(() => expect(mount.querySelector<HTMLButtonElement>('#save-auto-download')?.disabled).toBe(false))
    submit('#auto-download-heading ~ form')
    await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith('set_auto_download_policy', {
      policy: { enabled: false, max_managed_bytes: 10000000000, reserve_free_bytes: 268435456 },
    }))
  })

  it('keeps policy controls available and reports an inaccessible folder', async () => {
    const fallback = vi.mocked(invoke).getMockImplementation()!
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'auto_download_policy') return {
        enabled: true, max_managed_bytes: 5000000000, reserve_free_bytes: 256000000,
        used_bytes: 0, storage_directory: 'D:/Music/managed-audio', storage_directory_available: false,
      }
      return fallback(command, args)
    })
    await signIn()
    mount.querySelector<HTMLButtonElement>('#open-settings')!.click()
    await vi.waitFor(() => expect(mount.querySelector('#open-general-settings')).not.toBeNull())
    mount.querySelector<HTMLButtonElement>('#open-general-settings')!.click()
    await vi.waitFor(() => expect(mount.querySelector('[aria-labelledby="auto-download-heading"] [role="alert"]')?.textContent).toContain('Could not create the folder'))
    expect(mount.querySelector('#auto-download-enabled')).not.toBeNull()
  })

  it('changes the local download root through the native profile command', async () => {
    const fallback = vi.mocked(invoke).getMockImplementation()!
    const policy = {
      enabled: true, max_managed_bytes: 5000000000, reserve_free_bytes: 256000000,
      used_bytes: 0, storage_directory: 'C:/Default/managed-audio', storage_directory_available: true, storage_root: null,
    }
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'auto_download_policy') return policy
      if (command === 'set_download_directory') return {
        ...policy, storage_root: (args as { root: string }).root,
        storage_directory: 'D:/Music/profile',
      }
      return fallback(command, args)
    })
    await signIn()
    mount.querySelector<HTMLButtonElement>('#open-settings')!.click()
    await vi.waitFor(() => expect(mount.querySelector('#open-general-settings')).not.toBeNull())
    mount.querySelector<HTMLButtonElement>('#open-general-settings')!.click()
    await vi.waitFor(() => expect(mount.querySelector('#auto-download-root')).not.toBeNull())
    expect(mount.querySelector('#change-download-directory')).toBeNull()
    enter('#auto-download-root', 'D:/Music')
    await vi.waitFor(() => expect(mount.querySelector<HTMLButtonElement>('#change-download-directory')?.disabled).toBe(false))
    mount.querySelector<HTMLButtonElement>('#change-download-directory')!.click()
    await vi.waitFor(() => expect(mount.textContent).toContain('D:/Music/profile'))
    expect(invoke).toHaveBeenCalledWith('set_download_directory', { root: 'D:/Music', progress: expect.anything() })
    expect(mount.querySelector('#change-download-directory')).toBeNull()
    expect(mount.querySelector('[aria-labelledby="auto-download-heading"]')?.textContent).not.toContain('Download folder changed')
    expect(mount.querySelector('#directory-migration-title')?.textContent).toContain('Move complete')
    mount.querySelector<HTMLButtonElement>('#close-directory-migration')!.click()
    await vi.waitFor(() => expect(mount.querySelector('#directory-migration-title')).toBeNull())
  })
})
