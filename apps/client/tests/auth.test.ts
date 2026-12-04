import { invoke } from '@tauri-apps/api/core'
import { createApp, nextTick } from 'vue'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import App from '../src/app/App.vue'
import { createAppI18n } from '../src/shared/i18n'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn(), isTauri: () => true }))

const mount = document.createElement('div')
const user = {
  id: 'b6f128db-af80-46c9-b3c1-8c72dd31bb30',
  username: 'Listener',
  role: 'user',
  status: 'active',
  version: 1,
}
let app: ReturnType<typeof createApp>

beforeEach(async () => {
  localStorage.clear()
  vi.mocked(invoke).mockReset()
  vi.mocked(invoke).mockImplementation(async (command) => {
    if (command === 'native_runtime') return { platform: 'windows', architecture: 'x86_64', version: '0.1.0' }
    if (command === 'auth_connect') return user
    return null
  })
  app = createApp(App).use(createAppI18n('en'))
  document.body.append(mount)
  app.mount(mount)
  await vi.waitFor(() => expect(mount.querySelector('#auth-username')).not.toBeNull())
})

afterEach(() => {
  app.unmount()
  mount.remove()
})

function enter(id: string, value: string) {
  const control = mount.querySelector<HTMLInputElement>(id)!
  control.value = value
  control.dispatchEvent(new Event('input', { bubbles: true }))
}

describe('account screen', () => {
  it('signs in through the native adapter, renders the account, and signs out', async () => {
    enter('#auth-username', 'Listener')
    enter('#auth-password', 'synthetic local password')
    mount.querySelector('form')!.dispatchEvent(new Event('submit', { bubbles: true, cancelable: true }))
    await vi.waitFor(() => expect(mount.querySelector('#auth-account')?.textContent).toBe('Listener'))
    expect(invoke).toHaveBeenCalledWith('auth_connect', {
      input: { serverUrl: 'http://127.0.0.1:8787', username: 'Listener', password: 'synthetic local password' },
    })
    expect(JSON.stringify(localStorage)).not.toContain('synthetic local password')
    mount.querySelector<HTMLButtonElement>('#auth-signout')!.click()
    await vi.waitFor(() => expect(mount.querySelector('#auth-username')).not.toBeNull())
    expect(invoke).toHaveBeenCalledWith('auth_logout')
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
