import type { DirectoryProgress } from '../src/shared/platform/downloads'
import { invoke } from '@tauri-apps/api/core'
import { describe, expect, it, vi } from 'vitest'
import { isNavigationFailure, NavigationFailureType } from 'vue-router'
import { launchConfetti } from '../src/shared/ui/confetti'
import { enter, getRouter, mount, signIn, submit } from './support/authHarness'

vi.mock('../src/shared/ui/confetti', () => ({ launchConfetti: vi.fn() }))

vi.mock('@tauri-apps/api/core', () => ({
  invoke: vi.fn(),
  isTauri: () => true,
  Channel: class { onmessage = vi.fn() },
}))

describe('local download settings', () => {
  it('shows accounted bytes, saves only policy, and preserves unchanged byte limits', async () => {
    const fallback = vi.mocked(invoke).getMockImplementation()!
    let policy = { enabled: true, auto_cleanup_enabled: true, max_managed_bytes: 5368709120, reserve_free_bytes: 268435456 }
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
      policy: { enabled: false, auto_cleanup_enabled: true, max_managed_bytes: 5368709120, reserve_free_bytes: 268435456 },
    }))
    await vi.waitFor(() => expect(mount.querySelector('#save-auto-download')).toBeNull())
    enter('#auto-download-budget', '10')
    await vi.waitFor(() => expect(mount.querySelector<HTMLButtonElement>('#save-auto-download')?.disabled).toBe(false))
    submit('#auto-download-heading ~ form')
    await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith('set_auto_download_policy', {
      policy: { enabled: false, auto_cleanup_enabled: true, max_managed_bytes: 10000000000, reserve_free_bytes: 268435456 },
    }))
  })

  it('saves automatic cleanup independently and restores it when reopening settings', async () => {
    const fallback = vi.mocked(invoke).getMockImplementation()!
    let policy = { enabled: true, auto_cleanup_enabled: true, max_managed_bytes: 5368709120, reserve_free_bytes: 268435456 }
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'auto_download_policy') return { ...policy, used_bytes: 0, storage_directory: '', storage_root: null }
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
    await vi.waitFor(() => expect(mount.querySelector('#auto-cleanup-enabled')?.getAttribute('aria-checked')).toBe('true'))
    mount.querySelector<HTMLButtonElement>('#auto-cleanup-enabled')!.click()
    await vi.waitFor(() => expect(mount.querySelector<HTMLButtonElement>('#save-auto-download')?.disabled).toBe(false))
    submit('#auto-download-heading ~ form')
    await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith('set_auto_download_policy', {
      policy: { enabled: true, auto_cleanup_enabled: false, max_managed_bytes: 5368709120, reserve_free_bytes: 268435456 },
    }))
    await vi.waitFor(() => expect(mount.querySelector('#save-auto-download')).toBeNull())
    await getRouter().push('/settings')
    await vi.waitFor(() => expect(mount.querySelector('#open-general-settings')).not.toBeNull())
    mount.querySelector<HTMLButtonElement>('#open-general-settings')!.click()
    await vi.waitFor(() => expect(mount.querySelector('#auto-cleanup-enabled')?.getAttribute('aria-checked')).toBe('false'))
    expect(mount.querySelector('#auto-download-enabled')?.getAttribute('aria-checked')).toBe('true')
    mount.querySelector<HTMLButtonElement>('#auto-cleanup-enabled')!.click()
    await vi.waitFor(() => expect(mount.querySelector<HTMLButtonElement>('#save-auto-download')?.disabled).toBe(false))
    submit('#auto-download-heading ~ form')
    await vi.waitFor(() => expect(policy.auto_cleanup_enabled).toBe(true))
  })

  it('keeps policy controls available and reports an inaccessible folder', async () => {
    const fallback = vi.mocked(invoke).getMockImplementation()!
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'auto_download_policy') return {
        enabled: true, auto_cleanup_enabled: true, max_managed_bytes: 5000000000, reserve_free_bytes: 256000000,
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
    vi.mocked(launchConfetti).mockClear()
    const fallback = vi.mocked(invoke).getMockImplementation()!
    const policy = {
      enabled: true, auto_cleanup_enabled: true, max_managed_bytes: 5000000000, reserve_free_bytes: 256000000,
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
    expect(launchConfetti).not.toHaveBeenCalled()
    mount.querySelector<HTMLButtonElement>('#close-directory-migration')!.click()
    await vi.waitFor(() => expect(mount.querySelector('#directory-migration-title')).toBeNull())
    expect(launchConfetti).toHaveBeenCalledTimes(1)
  })

  it('blocks dismissal and route changes while moving and shows native progress', async () => {
    vi.mocked(launchConfetti).mockClear()
    const fallback = vi.mocked(invoke).getMockImplementation()!
    const policy = {
      enabled: true, auto_cleanup_enabled: true, max_managed_bytes: 5000000000, reserve_free_bytes: 256000000,
      used_bytes: 100, storage_directory: 'C:/Default/managed-audio', storage_directory_available: true, storage_root: null,
    }
    let complete: (() => void) | undefined
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'auto_download_policy') return policy
      if (command === 'set_download_directory') {
        const { progress } = args as { progress: { onmessage: (event: DirectoryProgress) => void } }
        progress.onmessage({ phase: 'copying', files_done: 1, files_total: 2, bytes_done: 50, bytes_total: 100 })
        await new Promise<void>(resolve => { complete = resolve })
        return { ...policy, storage_root: 'D:/Music', storage_directory: 'D:/Music/profile' }
      }
      return fallback(command, args)
    })
    await signIn()
    mount.querySelector<HTMLButtonElement>('#open-settings')!.click()
    await vi.waitFor(() => expect(mount.querySelector('#open-general-settings')).not.toBeNull())
    mount.querySelector<HTMLButtonElement>('#open-general-settings')!.click()
    await vi.waitFor(() => expect(mount.querySelector('#auto-download-root')).not.toBeNull())
    enter('#auto-download-root', 'D:/Music')
    await vi.waitFor(() => expect(mount.querySelector('#change-download-directory')).not.toBeNull())
    mount.querySelector<HTMLButtonElement>('#change-download-directory')!.click()
    await vi.waitFor(() => expect(mount.querySelector('dialog[data-modal-blocking="true"][open]')?.textContent).toContain('50%'))
    const dialog = mount.querySelector<HTMLDialogElement>('dialog[open]')!
    expect(dialog.querySelector('progress')?.value).toBe(50)
    dialog.dispatchEvent(new Event('cancel', { cancelable: true }))
    dialog.dispatchEvent(new MouseEvent('click', { bubbles: true, clientX: -1, clientY: -1 }))
    expect(mount.querySelector('#close-directory-migration')).toBeNull()
    // Wait for the actual navigation guard before resolving the native transfer.
    const router = getRouter()
    const failure = await router.push({ name: 'settings' })
    expect(isNavigationFailure(failure, NavigationFailureType.aborted)).toBe(true)
    expect(router.currentRoute.value.name).toBe('general-settings')
    expect(location.hash).toBe('#/settings/general')
    expect(mount.querySelector('dialog[data-modal-blocking="true"][open]')).not.toBeNull()
    expect(complete).toBeTypeOf('function')
    complete?.()
    await vi.waitFor(() => expect(mount.querySelector('#directory-migration-title')?.textContent).toContain('Move complete'))
    expect(mount.querySelector('dialog[open]')?.hasAttribute('data-modal-blocking')).toBe(false)
    expect(launchConfetti).not.toHaveBeenCalled()
    mount.querySelector('dialog[open]')?.dispatchEvent(new MouseEvent('click', { bubbles: true, clientX: -1, clientY: -1 }))
    await vi.waitFor(() => expect(mount.querySelector('#directory-migration-title')).toBeNull())
    expect(launchConfetti).toHaveBeenCalledTimes(1)
  })

  it.each(['error', 'warning'] as const)('does not celebrate a migration %s', async (outcome) => {
    vi.mocked(launchConfetti).mockClear()
    const fallback = vi.mocked(invoke).getMockImplementation()!
    const policy = {
      enabled: true, auto_cleanup_enabled: true, max_managed_bytes: 5000000000, reserve_free_bytes: 256000000,
      used_bytes: 100, storage_directory: 'C:/Default/managed-audio', storage_directory_available: true, storage_root: null,
    }
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'auto_download_policy') return policy
      if (command === 'set_download_directory') {
        if (outcome === 'error') throw new Error('Migration failed')
        return { ...policy, storage_root: 'D:/Music', storage_directory: 'D:/Music/profile', migration_cleanup_pending: true }
      }
      return fallback(command, args)
    })
    await signIn()
    mount.querySelector<HTMLButtonElement>('#open-settings')!.click()
    await vi.waitFor(() => expect(mount.querySelector('#open-general-settings')).not.toBeNull())
    mount.querySelector<HTMLButtonElement>('#open-general-settings')!.click()
    await vi.waitFor(() => expect(mount.querySelector('#auto-download-root')).not.toBeNull())
    enter('#auto-download-root', 'D:/Music')
    await vi.waitFor(() => expect(mount.querySelector('#change-download-directory')).not.toBeNull())
    mount.querySelector<HTMLButtonElement>('#change-download-directory')!.click()
    await vi.waitFor(() => expect(mount.querySelector('#close-directory-migration')).not.toBeNull())
    expect(mount.querySelector('#directory-migration-title')?.textContent).toContain(outcome === 'error' ? 'Could not move local music' : 'Music moved, cleanup incomplete')
    mount.querySelector<HTMLButtonElement>('#close-directory-migration')!.click()
    await vi.waitFor(() => expect(mount.querySelector('#directory-migration-title')).toBeNull())
    expect(launchConfetti).not.toHaveBeenCalled()
  })
})
