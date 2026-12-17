import type { SourceSettingsSnapshot } from '../src/shared/platform'
import { invoke } from '@tauri-apps/api/core'
import { describe, expect, it, vi } from 'vitest'
import { getRouter, mount, mountApp, signIn, unmountApp, user } from './support/authHarness'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn(), isTauri: () => true }))

const provider = (id: 'soundcloud' | 'youtube' | 'vk_music' | 'spotidownloader', editable = true): SourceSettingsSnapshot['providers'][number] => ({
  definition: {
    id,
    display_key: id,
    source: id === 'vk_music' || id === 'spotidownloader' ? null : id,
    runtime: editable ? 'yt_dlp' : id === 'spotidownloader' ? 'browser' : 'native',
    windows: editable ? ['search', 'stream', 'download'] : id === 'spotidownloader' ? ['manual', 'download'] : ['manual'],
    storage: editable ? ['download'] : [],
    android: [],
    declared_domains: [{ pattern: 'fixture.example', role: 'descriptor', admission: 'existing_target' }],
    observation_coverage: 'unknown',
    default_automatic: editable,
  },
  check_supported: editable,
  last_check: null,
  last_search_error: null,
})

function fixture(): SourceSettingsSnapshot {
  return {
    scope_token: 'local-profile-fixture',
    policy: { playback: {}, download: {} },
    invalid_policy: false,
    providers: [provider('soundcloud'), provider('youtube'), provider('vk_music', false)],
    observed_domains: [{ provider: 'soundcloud', hostname: 'observed.example', role: 'connectivity', observed_at_unix_seconds: 1800000000 }],
  }
}

async function click(selector: string) {
  await vi.waitFor(() => expect(mount.querySelector(selector)).not.toBeNull())
  mount.querySelector<HTMLButtonElement>(selector)!.click()
}

async function openSources() {
  await click('#open-settings')
  await click('#open-source-settings')
  await vi.waitFor(() => expect(mount.querySelector('#source-youtube-playback')).not.toBeNull())
}

describe('music source settings', () => {
  it('reads only local settings on navigation and saves independent order and enabled choices', async () => {
    const fallback = vi.mocked(invoke).getMockImplementation()!
    const state = fixture()
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'music_source_settings') return structuredClone(state)
      if (command === 'set_music_source_settings') {
        state.policy = structuredClone((args as { policy: SourceSettingsSnapshot['policy'] }).policy)
        return structuredClone(state)
      }
      return fallback(command, args)
    })
    await signIn()
    await openSources()
    expect(location.hash).toBe('#/settings/sources')
    expect(invoke).not.toHaveBeenCalledWith('probe_music_source_settings', expect.anything())
    expect(invoke).not.toHaveBeenCalledWith('storage_admin_overview')
    expect(mount.querySelector('#source-settings-storage')).toBeNull()
    expect(mount.querySelector('#source-vk_music-playback')).toBeNull()
    expect(mount.querySelector('#source-check-vk_music')).toBeNull()
    expect(mount.textContent).toContain('fixture.example')
    expect(mount.textContent).toContain('observed.example')
    expect(mount.textContent).toContain('Adapter traffic is not reliably observable')
    const domains = Array.from(mount.querySelectorAll<HTMLDetailsElement>('details'))
      .find(item => item.querySelector('summary')?.textContent?.includes('Domains and observations'))!
    expect(domains.open).toBe(false)
    domains.querySelector('summary')!.click()
    expect(domains.open).toBe(true)
    expect(invoke).not.toHaveBeenCalledWith('probe_music_source_settings', expect.anything())

    const order = (mode: string) => Array.from(mount.querySelectorAll(`#sources-${mode}-title + ol [role="switch"]`), node => node.id)
    expect(order('playback')).toEqual(['source-soundcloud-playback', 'source-youtube-playback'])
    expect(order('download')).toEqual(['source-soundcloud-download', 'source-youtube-download'])
    const move = mount.querySelector<HTMLButtonElement>('#source-youtube-playback-up')!
    move.focus()
    move.click()
    await vi.waitFor(() => expect(document.activeElement?.id).toBe('source-youtube-playback'))
    expect(order('playback')).toEqual(['source-youtube-playback', 'source-soundcloud-playback'])
    expect(order('download')).toEqual(['source-soundcloud-download', 'source-youtube-download'])
    await click('#source-soundcloud-download')
    await click('#save-music-sources')
    await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith('set_music_source_settings', {
      scopeToken: 'local-profile-fixture',
      policy: {
        playback: { youtube: { enabled: true, priority: 0 }, soundcloud: { enabled: true, priority: 1 } },
        download: { soundcloud: { enabled: false, priority: null } },
      },
    }))
    await vi.waitFor(() => expect(mount.textContent).toContain('Source settings saved.'))
    unmountApp()
    await getRouter().replace({ name: 'catalog' })
    mountApp()
    await vi.waitFor(() => expect(mount.querySelector('#auth-username')).not.toBeNull())
    await signIn()
    await openSources()
    await vi.waitFor(() => expect(mount.querySelector('#source-soundcloud-download')?.getAttribute('aria-checked')).toBe('false'))
    expect(mount.querySelector('#source-youtube-playback')?.getAttribute('aria-checked')).toBe('true')
  })

  it('keeps the assisted source off by default, ranks it in downloads, and saves without opening a window', async () => {
    const fallback = vi.mocked(invoke).getMockImplementation()!
    const state = fixture()
    state.providers.push(provider('spotidownloader', false))
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'music_source_settings') return structuredClone(state)
      if (command === 'set_music_source_settings') {
        state.policy = structuredClone((args as { policy: SourceSettingsSnapshot['policy'] }).policy)
        return structuredClone(state)
      }
      return fallback(command, args)
    })
    await signIn()
    await openSources()
    expect(mount.querySelector('#source-spotidownloader-playback')).toBeNull()
    expect(mount.querySelector('#source-spotidownloader-download')?.getAttribute('aria-checked')).toBe('false')
    await click('#source-spotidownloader-download')
    await click('#source-spotidownloader-download-up')
    await click('#source-spotidownloader-download-up')
    await click('#save-music-sources')
    await vi.waitFor(() => expect(state.policy.download.spotidownloader).toEqual({ enabled: true, priority: 0 }))
    expect(invoke).not.toHaveBeenCalledWith('download_import_file', expect.anything())
  })

  it('checks an allowed source only on click and renders stable error labels, not raw errors', async () => {
    const fallback = vi.mocked(invoke).getMockImplementation()!
    const state = fixture()
    state.policy.playback.soundcloud = { enabled: false, priority: null }
    state.policy.download.soundcloud = { enabled: false, priority: null }
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'music_source_settings') return state
      if (command === 'probe_music_source_settings') throw new Error('https://secret.example/path?ticket=secret')
      return fallback(command, args)
    })
    await signIn()
    await openSources()
    expect(mount.querySelector<HTMLButtonElement>('#source-check-soundcloud')?.disabled).toBe(true)
    await click('#source-check-youtube')
    await vi.waitFor(() => expect(mount.textContent).toContain('Could not read or update source settings'))
    expect(invoke).toHaveBeenCalledWith('probe_music_source_settings', { scopeToken: 'local-profile-fixture', provider: 'youtube' })
    expect(mount.textContent).not.toContain('secret.example')
  })

  it('does not enter source settings on an unsupported platform', async () => {
    const fallback = vi.mocked(invoke).getMockImplementation()!
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'auth_connect') return user
      if (command === 'native_runtime') return { platform: 'android', version: '0.1.0', capabilities: { secure_credentials: true } }
      return fallback(command, args)
    })
    unmountApp()
    mountApp()
    await vi.waitFor(() => expect(mount.querySelector('#auth-username')).not.toBeNull())
    await signIn()
    await click('#open-settings')
    expect(mount.querySelector('#open-source-settings')).toBeNull()
    await getRouter().push({ name: 'source-settings' })
    await vi.waitFor(() => expect(location.hash).toBe('#/settings'))
    expect(invoke).not.toHaveBeenCalledWith('music_source_settings')
  })
})
