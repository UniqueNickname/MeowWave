import { invoke } from '@tauri-apps/api/core'
import { describe, expect, it, vi } from 'vitest'
import { nextTick } from 'vue'
import { android, enter, mount, mountApp, openAccountSettings, signIn, submit, unmountApp, user } from './support/authHarness'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn(), isTauri: () => true }))

describe('account screen', () => {
  it('does not offer sign-in when the native runtime has no credential vault', async () => {
    const fallback = vi.mocked(invoke).getMockImplementation()!
    unmountApp()
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'native_runtime') return { platform: 'android', architecture: 'aarch64', version: '0.1.0', capabilities: {} }
      return fallback(command, args)
    })
    mountApp()
    await vi.waitFor(() => expect(mount.querySelector('[role=alert]')?.textContent).toContain('Secure session storage'))
    expect(mount.querySelector('form')).toBeNull()
    expect(invoke).not.toHaveBeenCalledWith('auth_connect', expect.anything())
  })

  it('signs in through the native adapter, renders the account, and signs out', async () => {
    enter('#auth-username', 'Listener')
    enter('#auth-password', 'synthetic local password')
    mount.querySelector('form')!.dispatchEvent(new Event('submit', { bubbles: true, cancelable: true }))
    await vi.waitFor(() => expect(mount.querySelector('#open-account')).not.toBeNull())
    expect(mount.querySelector('#auth-account')).toBeNull()
    await openAccountSettings()
    await vi.waitFor(() => expect(mount.querySelector('#auth-account')?.textContent).toBe('Listener'))
    expect(location.hash).toBe('#/settings/account')
    expect(invoke).toHaveBeenCalledWith('auth_connect', {
      input: { serverUrl: 'http://127.0.0.1:8787', username: 'Listener', password: 'synthetic local password' },
    })
    expect(JSON.stringify(localStorage)).not.toContain('synthetic local password')
    mount.querySelector<HTMLButtonElement>('#auth-signout')!.click()
    await vi.waitFor(() => expect(mount.querySelector('#auth-username')).not.toBeNull())
    expect(invoke).toHaveBeenCalledWith('auth_logout')
  })

  it('shows a stable error when the server reports a deleted account', async () => {
    // MW-10: ACCOUNT_DELETED (401) maps to a stable i18n key on the access
    // screen.  The full local-profile cleanup belongs to MW-12.
    const fallback = vi.mocked(invoke).getMockImplementation()!
    unmountApp()
    const deleted = vi.fn().mockRejectedValue('ACCOUNT_DELETED')
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'auth_profile') return deleted()
      return fallback(command, args)
    })
    mountApp()
    await vi.waitFor(() =>
      expect(mount.querySelector('[role=alert]')?.textContent).toContain('deleted'),
    )
    expect(mount.querySelector('#auth-username')).not.toBeNull()
    expect(mount.querySelector('form')).not.toBeNull()
  })

  it('retains offline access when network reauthentication is required', async () => {
    const fallback = vi.mocked(invoke).getMockImplementation()!
    unmountApp()
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'auth_profile') return { ...user, network_reauth_required: true }
      return fallback(command, args)
    })
    mountApp()
    await vi.waitFor(() => expect(mount.querySelector('#catalog-query')).not.toBeNull())
    expect(mount.querySelector('[role=status]')?.textContent).toContain('offline')
    expect(mount.querySelector('#auth-username')).toBeNull()
  })

  it('shows a localized error and clears the password on a failed registration', async () => {
    vi.mocked(invoke).mockRejectedValueOnce('AUTH_INVALID_CREDENTIALS')
    mount.querySelector<HTMLButtonElement>('#auth-toggle-mode')!.click()
    await nextTick()
    enter('#auth-username', 'Listener')
    enter('#auth-password', 'synthetic local password')
    enter('#auth-invite', 'test invitation')
    enter('#auth-confirmation', 'synthetic local password')
    mount.querySelector('form')!.dispatchEvent(new Event('submit', { bubbles: true, cancelable: true }))
    await vi.waitFor(() => expect(mount.querySelector('[role=alert]')?.textContent).toContain('invitation'))
    expect(mount.querySelector<HTMLInputElement>('#auth-password')?.value).toBe('')
    expect(invoke).toHaveBeenCalledWith('auth_connect', {
      input: { serverUrl: 'http://127.0.0.1:8787', username: 'Listener', password: 'synthetic local password', invite: 'test invitation' },
    })
  })

  it('loads the next device page and revokes another device', async () => {
    enter('#auth-username', 'Listener')
    enter('#auth-password', 'synthetic local password')
    mount.querySelector('form')!.dispatchEvent(new Event('submit', { bubbles: true, cancelable: true }))
    await vi.waitFor(() => expect(mount.querySelector('#open-account')).not.toBeNull())
    await openAccountSettings()
    const section = '[aria-labelledby="devices-heading"]'
    await vi.waitFor(() => expect(mount.querySelector(section)?.textContent).toContain('Current device'))
    const more = mount.querySelector<HTMLButtonElement>(`${section} > button`)!
    more.click()
    const revoke = '[aria-label="Revoke access for MeowWave for Android"]'
    await vi.waitFor(() => expect(mount.querySelector(revoke)).not.toBeNull())
    expect(invoke).toHaveBeenCalledWith('auth_devices', { cursor: 'opaque-cursor' })
    expect(mount.querySelector('[aria-label="Revoke access for MeowWave for Windows"]')).toBeNull()
    mount.querySelector<HTMLButtonElement>(revoke)!.click()
    await vi.waitFor(() => expect(mount.querySelector(section)?.textContent).toContain('Access revoked'))
    expect(invoke).toHaveBeenCalledWith('auth_revoke_device', { deviceId: android.id })
  })

  it('changes the username without replacing the account and shows conflicts inline', async () => {
    const fallback = vi.mocked(invoke).getMockImplementation()!
    let attempts = 0
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'auth_change_username') {
        if (++attempts === 1) throw Object.assign(new Error('Name taken'), { code: 'AUTH_USERNAME_TAKEN' })
        return { ...user, username: 'New Listener', version: 2 }
      }
      return fallback(command, args)
    })
    await signIn()
    await openAccountSettings()
    await vi.waitFor(() => expect(mount.querySelector('#auth-edit-username')).not.toBeNull())
    mount.querySelector<HTMLButtonElement>('#auth-edit-username')!.click()
    await vi.waitFor(() => expect(mount.querySelector('#auth-new-username')).not.toBeNull())
    enter('#auth-new-username', 'New Listener')
    enter('#auth-current-password', 'synthetic local password')
    submit('#auth-username-form')
    await vi.waitFor(() => expect(mount.querySelector('#auth-username-form [role=alert]')?.textContent).toContain('already taken'))
    expect((mount.querySelector('#auth-current-password') as HTMLInputElement).value).toBe('')
    expect(mount.querySelector('#auth-account')?.textContent).toBe('Listener')
    enter('#auth-current-password', 'synthetic local password')
    submit('#auth-username-form')
    await vi.waitFor(() => expect(mount.querySelector('#auth-account')?.textContent).toBe('New Listener'))
    expect(mount.querySelector('#auth-username-form')).toBeNull()
    expect(mount.textContent).toContain('Username updated.')
    expect(invoke).toHaveBeenCalledWith('auth_change_username', { username: 'New Listener', currentPassword: 'synthetic local password' })
    expect(invoke).not.toHaveBeenCalledWith('auth_logout')
  })

  it('opens full-page settings before sign-in and returns to the access screen', async () => {
    mount.querySelector<HTMLButtonElement>('#open-settings')!.click()
    await vi.waitFor(() => expect(mount.querySelector('main h1')?.textContent).toBe('Settings'))
    expect(location.hash).toBe('#/settings')
    expect(mount.querySelector('dialog')).toBeNull()
    expect(mount.querySelector('#locale')).toBeNull()
    mount.querySelector<HTMLButtonElement>('#open-general-settings')!.click()
    await vi.waitFor(() => expect(mount.querySelector('#locale')).not.toBeNull())
    mount.querySelector<HTMLButtonElement>('#settings-back')!.click()
    await vi.waitFor(() => expect(mount.querySelector('#open-general-settings')).not.toBeNull())
    mount.querySelector<HTMLButtonElement>('#settings-back')!.click()
    await vi.waitFor(() => expect(mount.querySelector('#auth-username')).not.toBeNull())
  })

  it('requires matching passwords before sending an invitation registration', async () => {
    mount.querySelector<HTMLButtonElement>('#auth-toggle-mode')!.click()
    await nextTick()
    enter('#auth-password', 'synthetic local password')
    enter('#auth-confirmation', 'different password')
    mount.querySelector('form')!.dispatchEvent(new Event('submit', { bubbles: true, cancelable: true }))
    await nextTick()
    expect(mount.querySelector('[role=alert]')?.textContent).toBe('The passwords do not match.')
    expect(vi.mocked(invoke).mock.calls.some(([name]) => name === 'auth_connect')).toBe(false)
  })
})
