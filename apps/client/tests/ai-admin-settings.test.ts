import type { AiSettings } from '../src/shared/platform'
import { invoke } from '@tauri-apps/api/core'
import { describe, expect, it, vi } from 'vitest'
import { changeFromDraft, checkConfig, emptyDraft, toDraft } from '../src/features/ai-admin/model/form'
import { getRouter, mount, mountApp, signIn, unmountApp, user } from './support/authHarness'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn(), isTauri: () => true }))

const settings: AiSettings = {
  version: 3,
  config: { enabled: false, base_url: 'http://127.0.0.1:11434/v1', api_key: null, model: 'llama3.1' },
}

function adminHarness() {
  const fallback = vi.mocked(invoke).getMockImplementation()!
  const state = { version: 3, config: { ...settings.config } }
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === 'auth_connect') return { ...user, role: 'admin' }
    if (command === 'ai_admin_read') return structuredClone(state)
    if (command === 'ai_admin_save') {
      const change = (args as { change: { action: string, config?: AiSettings['config'] } }).change
      state.version += 1
      if (change.action === 'reset') {
        state.config = { enabled: false, base_url: null, api_key: null, model: null }
      } else if (change.config) {
        state.config = change.config
      }
      return { version: state.version }
    }
    if (command === 'ai_admin_check') return { ok: true, latency_ms: 42 }
    return fallback(command, args)
  })
  return state
}

async function click(selector: string) {
  await vi.waitFor(() => expect(mount.querySelector(selector)).not.toBeNull())
  mount.querySelector<HTMLButtonElement>(selector)!.click()
}

async function clickText(text: string) {
  await vi.waitFor(() => {
    expect(Array.from(mount.querySelectorAll('button')).some(button => button.textContent?.trim() === text)).toBe(true)
  })
  Array.from(mount.querySelectorAll<HTMLButtonElement>('button')).find(button => button.textContent?.trim() === text)!.click()
}

function enter(selector: string, value: string) {
  const control = mount.querySelector<HTMLInputElement>(selector)!
  control.value = value
  control.dispatchEvent(new Event('input', { bubbles: true }))
}

describe('ai admin settings form model', () => {
  it('keeps the draft empty, reads settings and trims saved values', () => {
    expect(emptyDraft()).toEqual({ enabled: false, base_url: '', api_key: '', model: '' })
    expect(toDraft({ version: 1, config: { enabled: true, base_url: null, api_key: null, model: null } }))
      .toEqual({ enabled: true, base_url: '', api_key: '', model: '' })
    const change = changeFromDraft({ enabled: true, base_url: ' https://api.openai.com/v1 ', api_key: ' sk-1 ', model: ' gpt-4o-mini ' }, 7)
    expect(change).toEqual({
      action: 'save',
      version: 7,
      config: { enabled: true, base_url: 'https://api.openai.com/v1', api_key: 'sk-1', model: 'gpt-4o-mini' },
    })
    expect(checkConfig({ enabled: false, base_url: 'http://x', api_key: '', model: '' }))
      .toEqual({ enabled: false, base_url: 'http://x', api_key: null, model: null })
  })

  it('does not enable an assistant with no selected model', () => {
    expect(changeFromDraft({ ...emptyDraft(), enabled: true }, 1)).toBeUndefined()
    expect(changeFromDraft(emptyDraft(), 1)).toBeDefined()
  })

  it('rejects overlong fields and a non-http address', () => {
    expect(changeFromDraft({ enabled: true, base_url: `https://${'a'.repeat(2044)}`, api_key: '', model: '' }, 1)).toBeUndefined()
    expect(changeFromDraft({ enabled: true, base_url: 'ftp://example.com', api_key: '', model: '' }, 1)).toBeUndefined()
    expect(changeFromDraft({ enabled: true, base_url: '', api_key: 'k'.repeat(513), model: '' }, 1)).toBeUndefined()
    expect(changeFromDraft({ enabled: true, base_url: '', api_key: '', model: 'm'.repeat(129) }, 1)).toBeUndefined()
  })
})

describe('ai admin settings page', () => {
  it('stays hidden for a plain user', async () => {
    await signIn()
    await click('#open-settings')
    expect(mount.querySelector('#open-ai-settings')).toBeNull()
    await getRouter().push({ name: 'ai-settings' })
    await vi.waitFor(() => expect(location.hash).toBe('#/settings'))
    expect(invoke).not.toHaveBeenCalledWith('ai_admin_read')
  })

  it('loads, edits, saves and confirms the connection for an admin', async () => {
    adminHarness()
    await signIn()
    await click('#open-settings')
    await click('#open-ai-settings')
    await vi.waitFor(() => expect(mount.querySelector('#ai-model')).not.toBeNull())
    expect(location.hash).toBe('#/settings/ai')
    expect(invoke).toHaveBeenCalledWith('ai_admin_read')
    expect(mount.querySelector<HTMLInputElement>('#ai-base-url')!.value).toBe('http://127.0.0.1:11434/v1')
    expect(mount.querySelector<HTMLInputElement>('#ai-model')!.value).toBe('llama3.1')
    const save = mount.querySelector<HTMLButtonElement>('#ai-save')!
    expect(save.disabled).toBe(true)

    mount.querySelector<HTMLElement>('#ai-enabled')!.click()
    enter('#ai-model', 'qwen2.5:14b')
    await vi.waitFor(() => expect(save.disabled).toBe(false))
    await click('#ai-check')
    await vi.waitFor(() => expect(mount.textContent).toContain('Connection established, answered in 42 ms'))
    expect(invoke).toHaveBeenCalledWith('ai_admin_check', { config: { enabled: true, base_url: 'http://127.0.0.1:11434/v1', api_key: null, model: 'qwen2.5:14b' } })

    await click('#ai-save')
    await vi.waitFor(() => expect(mount.textContent).toContain('Settings saved'))
    expect(vi.mocked(invoke).mock.calls.some(([command, args]) => command === 'ai_admin_save'
      && (args as { change: { config: { model: string } } }).change.config.model === 'qwen2.5:14b')).toBe(true)
    await vi.waitFor(() => expect(mount.querySelector<HTMLInputElement>('#ai-model')!.value).toBe('qwen2.5:14b'))
    expect(mount.querySelector('#ai-enabled')!.getAttribute('aria-checked')).toBe('true')
  })

  it('resets to defaults after confirmation and keeps the key masked', async () => {
    const fallback = vi.mocked(invoke).getMockImplementation()!
    const state: { version: number, config: AiSettings['config'] } = { version: 1, config: { enabled: true, base_url: null, api_key: '••••last4', model: 'deepseek-r1' } }
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'auth_connect') return { ...user, role: 'admin' }
      if (command === 'ai_admin_read') return structuredClone(state)
      if (command === 'ai_admin_save') {
        state.config = { enabled: false, base_url: null, api_key: null, model: null }
        return { version: (state.version += 1) }
      }
      return fallback(command, args)
    })
    await signIn()
    await click('#open-settings')
    await click('#open-ai-settings')
    await vi.waitFor(() => expect(mount.querySelector('#ai-model')).not.toBeNull())
    expect(mount.querySelector<HTMLInputElement>('#ai-api-key')!.value).toBe('••••last4')
    await clickText('Reset to defaults')
    await clickText('Reset settings')
    await vi.waitFor(() => expect(mount.textContent).toContain('Settings saved'))
    expect(invoke).toHaveBeenCalledWith('ai_admin_save', expect.objectContaining({
      change: { action: 'reset', version: 1 },
    }))
    await vi.waitFor(() => expect(mount.querySelector<HTMLInputElement>('#ai-model')!.value).toBe(''))
    expect(mount.querySelector('#ai-enabled')!.getAttribute('aria-checked')).toBe('false')
  })

  it('shows a conflict and reloads instead of overwriting a newer version', async () => {
    const fallback = vi.mocked(invoke).getMockImplementation()!
    let conflict = true
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'auth_connect') return { ...user, role: 'admin' }
      if (command === 'ai_admin_read') return { version: conflict ? 5 : 6, config: { ...settings.config, model: 'newer-model' } }
      if (command === 'ai_admin_save') {
        if (conflict) throw new Error('SYNC_CONFLICT')
        return { version: 6 }
      }
      return fallback(command, args)
    })
    await signIn()
    await click('#open-settings')
    await click('#open-ai-settings')
    await vi.waitFor(() => expect(mount.querySelector('#ai-model')).not.toBeNull())
    mount.querySelector<HTMLElement>('#ai-enabled')!.click()
    await click('#ai-save')
    await vi.waitFor(() => expect(mount.textContent).toContain('A newer version is already saved'))
    expect(mount.querySelector<HTMLButtonElement>('#ai-save')!.disabled).toBe(true)
    conflict = false
    await click('#ai-reload')
    await vi.waitFor(() => expect(mount.querySelector<HTMLInputElement>('#ai-model')!.value).toBe('newer-model'))
  })

  it('survives a remount and re-reads the server state', async () => {
    adminHarness()
    await signIn()
    await click('#open-settings')
    await click('#open-ai-settings')
    await vi.waitFor(() => expect(mount.querySelector('#ai-model')).not.toBeNull())
    unmountApp()
    mountApp()
    await vi.waitFor(() => expect(mount.querySelector('#auth-username')).not.toBeNull())
    await signIn()
    await click('#open-settings')
    await click('#open-ai-settings')
    await vi.waitFor(() => expect(mount.querySelector('#ai-model')).not.toBeNull())
    expect(mount.querySelector<HTMLInputElement>('#ai-model')!.value).toBe('llama3.1')
  })
})