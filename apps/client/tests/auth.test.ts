import { invoke } from '@tauri-apps/api/core'
import { afterEach, beforeEach, describe, expect, it, onTestFinished, vi } from 'vitest'
import { createApp, nextTick } from 'vue'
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
const windows = {
  id: '98aa7563-af80-46c9-b3c1-8c72dd31bb30',
  name: 'MeowWave for Windows',
  platform: 'windows',
  last_seen_at: '2026-12-04T00:00:00Z',
}
const android = {
  id: '09ae7563-af80-46c9-b3c1-8c72dd31bb30',
  name: 'MeowWave for Android',
  platform: 'android',
  last_seen_at: '2026-12-03T00:00:00Z',
}
const recording = {
  kind: 'recording',
  recording: {
    id: '98aa7563-af80-46c9-b3c1-8c72dd31bb30',
    title: 'Moonlit Signal',
    artists: [{ id: '09ae7563-af80-46c9-b3c1-8c72dd31bb30', name: 'Meadow Lines' }],
    duration_ms: 123000,
    version_kind: 'live',
  },
}
let app: ReturnType<typeof createApp>

beforeEach(async () => {
  history.replaceState(null, '', location.pathname)
  localStorage.clear()
  vi.mocked(invoke).mockReset()
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === 'native_runtime') return { platform: 'windows', architecture: 'x86_64', version: '0.1.0' }
    if (command === 'auth_connect') return user
    if (command === 'catalog_page') return { items: [], next_cursor: null }
    if (command === 'playlist_page') return { items: [], next_cursor: null }
    if (command === 'playlist_removal_conflicts') return []
    if (command === 'playlist_creation_conflicts') return []
    if (command === 'playlist_rename_conflicts') return []
    if (command === 'like_conflicts') return []
    if (command === 'auth_devices') {
      return args && 'cursor' in args && args.cursor
        ? { items: [android], current_device_id: windows.id, next_cursor: null }
        : { items: [windows], current_device_id: windows.id, next_cursor: 'opaque-cursor' }
    }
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

function submit(selector: string) {
  mount.querySelector(selector)!.dispatchEvent(new Event('submit', { bubbles: true, cancelable: true }))
}

async function signIn() {
  enter('#auth-username', 'Listener')
  enter('#auth-password', 'synthetic local password')
  submit('form')
  await vi.waitFor(() => expect(mount.querySelector('#catalog-query')).not.toBeNull())
}

describe('account screen', () => {
  it('retries a description edit at the displayed revision and discards a rename without a server copy', async () => {
    const fallback = vi.mocked(invoke).getMockImplementation()!
    let conflicts = [
      { op_id: 'edit', title: null, server_title: 'Server mix', description: '', server_description: 'Server notes', current_revision: 5, can_retry: true },
      { op_id: 'deleted', title: 'Removed mix', server_title: null, description: null, server_description: null, current_revision: null, can_retry: false },
    ]
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'playlist_rename_conflicts') return conflicts
      if (command === 'resolve_playlist_rename') {
        const { operationId } = args as { operationId: string }
        conflicts = conflicts.filter(({ op_id }) => op_id !== operationId)
        return null
      }
      return fallback(command, args)
    })
    await signIn()
    mount.querySelector<HTMLButtonElement>('#open-account')!.click()
    const review = '[aria-labelledby="playlist-rename-conflicts-heading"]'
    await vi.waitFor(() => expect(mount.querySelector(review)?.textContent).toContain('Server copy: Server mix'))
    expect(mount.querySelector(review)?.textContent).toContain('Your description: No description')
    expect(mount.querySelector(review)?.textContent).toContain('Server description: Server notes')
    expect(mount.querySelector(review)?.textContent).toContain('Current playlist revision 5')
    expect(mount.querySelectorAll(`${review} [data-action="retry"]`)).toHaveLength(1)
    mount.querySelector<HTMLButtonElement>(`${review} li:last-child [data-action="discard"]`)!.click()
    await vi.waitFor(() => expect(mount.querySelector(review)?.textContent).not.toContain('Removed mix'))
    expect(invoke).toHaveBeenCalledWith('resolve_playlist_rename', { operationId: 'deleted', action: 'discard', revision: null })
    mount.querySelector<HTMLButtonElement>(`${review} [data-action="retry"]`)!.click()
    await vi.waitFor(() => expect(mount.querySelector(review)).toBeNull())
    expect(invoke).toHaveBeenCalledWith('resolve_playlist_rename', { operationId: 'edit', action: 'retry', revision: 5 })
    expect(invoke).toHaveBeenCalledWith('sync_snapshot', expect.anything())
  })

  it('discards or retries conflicted playlist drafts from the account screen', async () => {
    const fallback = vi.mocked(invoke).getMockImplementation()!
    let conflicts = [
      { op_id: 'discard', title: 'Discard this mix', server_title: 'Server mix' },
      { op_id: 'retry', title: 'Keep this mix', server_title: null },
    ]
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'playlist_creation_conflicts') return conflicts
      if (command === 'playlist_page') return {
        items: conflicts.map(({ op_id, title }) => ({ id: op_id, title, revision: 1, item_count: 0, creation_status: 'conflict' })),
        next_cursor: null, cached: true,
      }
      if (command === 'resolve_playlist_creation') {
        const { operationId } = args as { operationId: string }
        conflicts = conflicts.filter(({ op_id }) => op_id !== operationId)
        return null
      }
      return fallback(command, args)
    })
    await signIn()
    await vi.waitFor(() => expect(mount.querySelector('#playlist-discard')).not.toBeNull())
    mount.querySelector<HTMLButtonElement>('#open-account')!.click()
    const review = '[aria-labelledby="playlist-creation-conflicts-heading"]'
    await vi.waitFor(() => expect(mount.querySelector(review)?.textContent).toContain('Server mix'))
    mount.querySelector<HTMLButtonElement>(`${review} [data-action="discard"]`)!.click()
    await vi.waitFor(() => expect(mount.querySelector('#playlist-discard')).toBeNull())
    expect(invoke).toHaveBeenCalledWith('resolve_playlist_creation', { operationId: 'discard', action: 'discard' })
    expect(invoke).not.toHaveBeenCalledWith('sync_snapshot', expect.anything())
    mount.querySelector<HTMLButtonElement>(`${review} [data-action="retry"]`)!.click()
    await vi.waitFor(() => expect(mount.querySelector(review)).toBeNull())
    expect(invoke).toHaveBeenCalledWith('resolve_playlist_creation', { operationId: 'retry', action: 'retry' })
    expect(invoke).toHaveBeenCalledWith('sync_snapshot', expect.anything())
  })

  it('clears the last discarded draft when there is no server snapshot', async () => {
    const fallback = vi.mocked(invoke).getMockImplementation()!
    const unavailable = vi.fn().mockRejectedValue('SERVER_UNREACHABLE')
    let discarded = false
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'playlist_page') {
        if (discarded) return unavailable()
        return { items: [{ id: 'draft', title: 'Local mix', revision: 1, item_count: 0, creation_status: 'conflict' }],
          next_cursor: null, cached: true }
      }
      if (command === 'playlist_creation_conflicts') {
        return discarded ? [] : [{ op_id: 'operation', title: 'Local mix', server_title: null }]
      }
      if (command === 'resolve_playlist_creation') {
        discarded = true
        return null
      }
      return fallback(command, args)
    })
    await signIn()
    await vi.waitFor(() => expect(mount.querySelector('#playlist-draft')).not.toBeNull())
    mount.querySelector<HTMLButtonElement>('#open-account')!.click()
    const discard = '[aria-labelledby="playlist-creation-conflicts-heading"] [data-action="discard"]'
    await vi.waitFor(() => expect(mount.querySelector(discard)).not.toBeNull())
    mount.querySelector<HTMLButtonElement>(discard)!.click()
    await vi.waitFor(() => expect(mount.querySelector('#playlist-draft')).toBeNull())
  })

  it('reviews a like conflict against the displayed revision', async () => {
    const fallback = vi.mocked(invoke).getMockImplementation()!
    let resolved = false
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'like_conflicts') return resolved ? [] : [{
        recording_id: recording.recording.id, title: 'Moonlit Signal', active: true, current_active: false, current_revision: 4,
      }]
      if (command === 'resolve_like') { resolved = true; return null }
      return fallback(command, args)
    })
    await signIn()
    mount.querySelector<HTMLButtonElement>('#open-account')!.click()
    const review = '[aria-labelledby="like-conflicts-heading"]'
    await vi.waitFor(() => expect(mount.querySelector(review)?.textContent).toContain('Moonlit Signal'))
    expect(mount.querySelector(review)?.textContent).toContain('Server: not liked')
    mount.querySelector<HTMLButtonElement>(`${review} button`)!.click()
    await vi.waitFor(() => expect(mount.querySelector(review)).toBeNull())
    expect(invoke).toHaveBeenCalledWith('resolve_like', { recordingId: recording.recording.id, revision: 4 })
  })

  it('lets the user confirm a conflicted removal against the displayed revision', async () => {
    const fallback = vi.mocked(invoke).getMockImplementation()!
    let resolved = false
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'playlist_removal_conflicts') return resolved ? [] : [{
        op_id: 'removal', item_id: 'position', action: 'remove', playlist_title: 'Desk Mix', track_title: 'Moonlit Signal', current_revision: 4,
      }]
      if (command === 'resolve_playlist_removal') {
        resolved = true
        return null
      }
      return fallback(command, args)
    })
    await signIn()
    mount.querySelector<HTMLButtonElement>('#open-account')!.click()
    const review = '[aria-labelledby="playlist-conflicts-heading"]'
    await vi.waitFor(() => expect(mount.querySelector(review)?.textContent).toContain('Moonlit Signal'))
    expect(mount.querySelector(review)?.textContent).toContain('Desk Mix')
    const confirm = [...mount.querySelectorAll<HTMLButtonElement>(`${review} button`)]
      .find(button => button.textContent?.includes('Confirm removal'))
    confirm!.click()
    await vi.waitFor(() => expect(mount.querySelector(review)).toBeNull())
    expect(invoke).toHaveBeenCalledWith('resolve_playlist_removal', { operationId: 'removal', revision: 4 })
    expect(invoke).toHaveBeenCalledWith('sync_snapshot', expect.anything())
  })

  it('cancels deletion without a server copy and confirms deletion on the displayed revision', async () => {
    const fallback = vi.mocked(invoke).getMockImplementation()!
    const playlist = { id: 'existing', title: 'Updated mix', revision: 5, item_count: 0 }
    let hidden = false
    let conflicts = [
      { op_id: 'gone', action: 'delete', playlist_id: 'removed', playlist_title: null, current_revision: null },
      { op_id: 'retry', action: 'delete', playlist_id: playlist.id, playlist_title: playlist.title, current_revision: 5 },
    ]
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'playlist_page') return { items: hidden ? [] : [playlist], next_cursor: null, cached: false }
      if (command === 'playlist_removal_conflicts') return conflicts
      if (command === 'resolve_playlist_removal') {
        const { operationId } = args as { operationId: string }
        conflicts = conflicts.filter(conflict => conflict.op_id !== operationId)
        if (operationId === 'retry') hidden = true
        return null
      }
      return fallback(command, args)
    })
    await signIn()
    await vi.waitFor(() => expect(mount.querySelector('#playlist-existing')).not.toBeNull())
    mount.querySelector<HTMLButtonElement>('#open-account')!.click()
    const review = '[aria-labelledby="playlist-conflicts-heading"]'
    await vi.waitFor(() => expect(mount.querySelector(review)?.textContent).toContain('Updated mix'))
    expect(mount.querySelector(review)?.textContent).toContain('Current playlist revision 5')
    const buttons = (text: string) => [...mount.querySelectorAll<HTMLButtonElement>(`${review} button`)]
      .filter(button => button.textContent?.includes(text))
    expect(buttons('Confirm playlist deletion')).toHaveLength(1)
    buttons('Cancel playlist deletion')[0]!.click()
    await vi.waitFor(() => expect(buttons('Cancel playlist deletion')).toHaveLength(1))
    expect(invoke).toHaveBeenCalledWith('resolve_playlist_removal', { operationId: 'gone', revision: null })
    expect(invoke).not.toHaveBeenCalledWith('sync_snapshot', expect.anything())
    buttons('Confirm playlist deletion')[0]!.click()
    await vi.waitFor(() => expect(mount.querySelector('#playlist-existing')).toBeNull())
    expect(invoke).toHaveBeenCalledWith('resolve_playlist_removal', { operationId: 'retry', revision: 5 })
    expect(invoke).toHaveBeenCalledWith('sync_snapshot', expect.anything())
  })

  it('lets the user cancel a conflicted move without resending it against the new revision', async () => {
    const fallback = vi.mocked(invoke).getMockImplementation()!
    let resolved = false
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'playlist_removal_conflicts') return resolved ? [] : [{
        op_id: 'move', item_id: 'position', action: 'move', playlist_title: 'Desk Mix', track_title: 'Moonlit Signal', current_revision: 4,
      }]
      if (command === 'resolve_playlist_removal') {
        resolved = true
        return null
      }
      return fallback(command, args)
    })
    await signIn()
    mount.querySelector<HTMLButtonElement>('#open-account')!.click()
    const review = '[aria-labelledby="playlist-conflicts-heading"]'
    await vi.waitFor(() => expect(mount.querySelector(review)?.textContent).toContain('Cancel move'))
    const buttons = mount.querySelectorAll<HTMLButtonElement>(`${review} button`)
    expect(buttons).toHaveLength(1)
    buttons[0]!.click()
    await vi.waitFor(() => expect(mount.querySelector(review)).toBeNull())
    expect(invoke).toHaveBeenCalledWith('resolve_playlist_removal', { operationId: 'move', revision: null })
  })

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

  it('signs in through the native adapter, renders the account, and signs out', async () => {
    enter('#auth-username', 'Listener')
    enter('#auth-password', 'synthetic local password')
    mount.querySelector('form')!.dispatchEvent(new Event('submit', { bubbles: true, cancelable: true }))
    await vi.waitFor(() => expect(mount.querySelector('#open-account')).not.toBeNull())
    expect(mount.querySelector('#auth-account')).toBeNull()
    mount.querySelector<HTMLButtonElement>('#open-account')!.click()
    await vi.waitFor(() => expect(mount.querySelector('#auth-account')?.textContent).toBe('Listener'))
    expect(location.hash).toBe('#/account')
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
    app.unmount()
    const deleted = vi.fn().mockRejectedValue('ACCOUNT_DELETED')
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'auth_profile') return deleted()
      return fallback(command, args)
    })
    app = createApp(App).use(createAppI18n('en'))
    app.mount(mount)
    await vi.waitFor(() =>
      expect(mount.querySelector('[role=alert]')?.textContent).toContain('deleted'),
    )
    expect(mount.querySelector('#auth-username')).not.toBeNull()
    expect(mount.querySelector('form')).not.toBeNull()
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
    mount.querySelector<HTMLButtonElement>('#open-account')!.click()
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

  it('opens full-page settings before sign-in and returns to the access screen', async () => {
    mount.querySelector<HTMLButtonElement>('#open-settings')!.click()
    await vi.waitFor(() => expect(mount.querySelector('main h1')?.textContent).toBe('Settings'))
    expect(location.hash).toBe('#/settings')
    expect(mount.querySelector('dialog')).toBeNull()
    expect(mount.querySelector('#theme')).not.toBeNull()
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

describe('shared catalog', () => {
  it('confirms offline playlist deletion and restores the card if sync reports a conflict', async () => {
    const fallback = vi.mocked(invoke).getMockImplementation()!
    const playlist = { id: 'mix', title: 'Desk Mix', revision: 3, item_count: 0 }
    let hidden = false
    let failed = false
    const online = vi.spyOn(window.navigator, 'onLine', 'get').mockReturnValue(false)
    onTestFinished(() => { online.mockRestore() })
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'playlist_page') return { items: hidden ? [] : [playlist], next_cursor: null, cached: true }
      if (command === 'playlist_items') return { playlist, items: [], next_cursor: null, cached: true }
      if (command === 'playlist_delete') {
        if (!failed) {
          failed = true
          throw new Error('SYNC_STORAGE_UNAVAILABLE')
        }
        hidden = true
        return null
      }
      if (command === 'sync_snapshot') {
        hidden = false
        throw Object.assign(new Error('Outbox conflict'), { code: 'OUTBOX_CONFLICT' })
      }
      return fallback(command, args)
    })
    await signIn()
    await vi.waitFor(() => expect(mount.querySelector('#playlist-mix button')).not.toBeNull())
    mount.querySelector<HTMLButtonElement>('#playlist-mix button')!.click()
    await vi.waitFor(() => expect(mount.querySelector('#playlist-delete')).not.toBeNull())
    mount.querySelector<HTMLButtonElement>('#playlist-delete')!.click()
    await nextTick()
    expect(mount.querySelector('#playlist-delete-form')?.textContent).toContain('Desk Mix')
    expect(document.activeElement?.id).toBe('playlist-delete-cancel')
    mount.querySelector<HTMLButtonElement>('#playlist-delete-cancel')!.click()
    await nextTick()
    expect(mount.querySelector('#playlist-delete-form')).toBeNull()
    expect(invoke).not.toHaveBeenCalledWith('playlist_delete', expect.anything())

    mount.querySelector<HTMLButtonElement>('#playlist-delete')!.click()
    await nextTick()
    submit('#playlist-delete-form')
    await vi.waitFor(() => expect(mount.querySelector('main [role="alert"]')?.textContent?.trim()).toBe('Could not delete the playlist.'))
    expect(mount.querySelector('#playlist-mix')).not.toBeNull()
    submit('#playlist-delete-form')
    await vi.waitFor(() => expect(mount.querySelector('#playlist-mix')).toBeNull())
    expect(mount.querySelector('#workspace-heading')?.textContent).not.toContain('Desk Mix')
    expect(invoke).toHaveBeenCalledWith('playlist_delete', {
      playlistId: playlist.id, operationId: expect.any(String), baseVersion: 3,
    })
    const attempts = vi.mocked(invoke).mock.calls.filter(([command]) => command === 'playlist_delete')
    expect(attempts).toHaveLength(2)
    expect(attempts[1]).toEqual(attempts[0])
    expect(invoke).not.toHaveBeenCalledWith('sync_snapshot', expect.anything())
    online.mockReturnValue(true)
    window.dispatchEvent(new Event('online'))
    await vi.waitFor(() => expect(mount.querySelector('#playlist-mix')).not.toBeNull())
  })

  it.each([
    ['#playlist-rename-title', 'Studio Mix', { title: 'Studio Mix' }],
    ['#playlist-description', 'For the studio', { description: 'For the studio' }],
    ['#playlist-description', '', { description: '' }],
  ])('queues a cached playlist edit to %s with %j', async (field, value, patch) => {
    const fallback = vi.mocked(invoke).getMockImplementation()!
    const playlist = { id: 'mix', title: 'Desk Mix', description: 'For the desk', revision: 3, item_count: 0 }
    let updated: typeof playlist & { metadata_status?: 'pending' } = playlist
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'playlist_page') return { items: [updated], next_cursor: null, cached: true }
      if (command === 'playlist_items') return { playlist: updated, items: [], next_cursor: null, cached: true }
      if (command === 'playlist_rename') {
        updated = { ...playlist, ...patch, metadata_status: 'pending' }
        return updated
      }
      return fallback(command, args)
    })
    await signIn()
    await vi.waitFor(() => expect(mount.querySelector('#playlist-mix button')).not.toBeNull())
    mount.querySelector<HTMLButtonElement>('#playlist-mix button')!.click()
    await vi.waitFor(() => expect(mount.querySelector('#playlist-rename')).not.toBeNull())
    mount.querySelector<HTMLButtonElement>('#playlist-rename')!.click()
    await nextTick()
    enter(field, value)
    submit('#playlist-rename-form')
    await vi.waitFor(() => expect(mount.querySelector('#playlist-rename-form')).toBeNull())
    expect(mount.querySelector('#workspace-heading')?.textContent).toContain(updated.title)
    expect(mount.querySelector('#playlist-mix')?.textContent).toContain(updated.title)
    expect(mount.querySelector('#playlist-current-description')?.textContent?.trim() ?? '').toBe(updated.description)
    expect(invoke).toHaveBeenCalledWith('playlist_rename', {
      playlistId: playlist.id, operationId: expect.any(String), baseVersion: 3, ...patch,
    })
  })

  it('queues a removal from a cached playlist and can reload the online list', async () => {
    const fallback = vi.mocked(invoke).getMockImplementation()!
    const playlist = { id: 'cached', title: 'Cached Mix', revision: 1, item_count: 1 }
    let cached = true
    let removed = false
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'playlist_page') return { items: [playlist], next_cursor: null, cached }
      if (command === 'playlist_remove') {
        removed = true
        return { ...playlist, item_count: 0, pending_removals: 1 }
      }
      if (command === 'playlist_items') return {
        playlist: removed ? { ...playlist, item_count: 0, pending_removals: 1 } : playlist,
        cached, next_cursor: null, items: removed ? [] : [
          { id: 'position', recording_id: recording.recording.id, position: 0, recording: recording.recording },
        ],
      }
      return fallback(command, args)
    })
    await signIn()
    await vi.waitFor(() => expect(mount.querySelector('#playlist-cached button')).not.toBeNull())
    expect(mount.querySelector('#library-new-playlist')).not.toBeNull()
    mount.querySelector<HTMLButtonElement>('#playlist-cached button')!.click()
    await vi.waitFor(() => expect(mount.querySelector('main ol')?.textContent).toContain('Moonlit Signal'))
    expect(Array.from(mount.querySelectorAll<HTMLButtonElement>('main [aria-label^="Move"]'), button => button.disabled)).toEqual([true, true])
    mount.querySelector<HTMLButtonElement>('main [aria-label^="Remove"]')!.click()
    await vi.waitFor(() => expect(mount.textContent).toContain('Changes are saved on this device'))
    expect(mount.querySelector('main ol')).toBeNull()
    expect(invoke).toHaveBeenCalledWith('playlist_remove', expect.objectContaining({ cached: true, baseVersion: 1 }))
    cached = false
    mount.querySelector<HTMLButtonElement>('#library-reload-playlists')!.click()
    await vi.waitFor(() => expect(mount.querySelector('#library-reload-playlists')).toBeNull())
  })

  it('adds a catalog track and retries its removal from the playlist', async () => {
    const fallback = vi.mocked(invoke).getMockImplementation()!
    const playlist = { id: 'existing', title: 'Desk Mix', revision: 1, item_count: 0 }
    const updated = { ...playlist, revision: 2, item_count: 1 }
    let removed = false
    let removals = 0
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'catalog_page') return { items: [recording], next_cursor: null }
      if (command === 'playlist_page') return { items: [playlist], next_cursor: null }
      if (command === 'playlist_insert') return updated
      if (command === 'playlist_remove') {
        if (++removals === 1) throw new Error('Simulated network failure')
        removed = true
        return { ...updated, revision: 3, item_count: 0 }
      }
      if (command === 'playlist_items' && removed) return { playlist: { ...updated, revision: 3, item_count: 0 }, next_cursor: null, items: [] }
      if (command === 'playlist_items') return { playlist: updated, next_cursor: null, items: [
        { id: 'position', recording_id: recording.recording.id, position: 0, recording: recording.recording },
      ] }
      return fallback(command, args)
    })
    await signIn()
    const add = '[aria-label="Add Moonlit Signal to playlist"]'
    await vi.waitFor(() => expect(mount.querySelector(add)).not.toBeNull())
    mount.querySelector<HTMLButtonElement>(add)!.click()
    await nextTick()
    submit('#playlist-add-track')
    await vi.waitFor(() => expect(mount.querySelector('main h1')?.textContent?.trim()).toBe('Desk Mix'))
    await vi.waitFor(() => expect(mount.querySelector('main ol')?.textContent).toContain('Moonlit Signal'))
    expect(invoke).toHaveBeenCalledWith('playlist_insert', expect.objectContaining({
      playlistId: playlist.id, input: expect.objectContaining({ action: 'insert', base_version: 1, recording_id: recording.recording.id }),
    }))
    const remove = '[aria-label="Remove Moonlit Signal from playlist"]'
    mount.querySelector<HTMLButtonElement>(remove)!.click()
    await vi.waitFor(() => expect(mount.querySelector('main [role=alert]')).not.toBeNull())
    mount.querySelector<HTMLButtonElement>(remove)!.click()
    await vi.waitFor(() => expect(mount.querySelector('main ol')).toBeNull())
    const calls = vi.mocked(invoke).mock.calls.filter(([name]) => name === 'playlist_remove')
    expect(calls).toHaveLength(2)
    expect(calls[0]).toEqual(calls[1])
  })

  it('queues an addition from the cached catalog and shows the locally saved position', async () => {
    const fallback = vi.mocked(invoke).getMockImplementation()!
    const playlist = { id: 'existing', title: 'Desk Mix', revision: 1, item_count: 0 }
    const updated = { ...playlist, item_count: 1, pending_insertions: 1 }
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'catalog_page') return { items: [recording], next_cursor: null, cached: true }
      if (command === 'playlist_page') return { items: [playlist], next_cursor: null, cached: true }
      if (command === 'playlist_insert') return updated
      if (command === 'playlist_items') return { playlist: updated, next_cursor: null, cached: true, items: [
        { id: 'position', recording_id: recording.recording.id, position: 0, recording: recording.recording, pending_insertion: true },
      ] }
      return fallback(command, args)
    })
    await signIn()
    const add = '[aria-label="Add Moonlit Signal to playlist"]'
    await vi.waitFor(() => expect(mount.querySelector(add)).not.toBeNull())
    mount.querySelector<HTMLButtonElement>(add)!.click()
    await nextTick()
    submit('#playlist-add-track')
    await vi.waitFor(() => expect(mount.querySelector('main ol')?.textContent).toContain('Moonlit Signal'))
    expect(invoke).toHaveBeenCalledWith('playlist_insert', expect.objectContaining({ playlistId: playlist.id, cached: true }))
    expect(mount.querySelector('main')?.textContent).toContain('Changes are saved on this device and waiting to sync.')
    expect(mount.querySelector<HTMLButtonElement>('[aria-label="Remove Moonlit Signal from playlist"]')?.disabled).toBe(true)
  })

  it('queues a move in a cached playlist and reloads the local order', async () => {
    const fallback = vi.mocked(invoke).getMockImplementation()!
    const playlist = { id: 'existing', title: 'Desk Mix', revision: 1, item_count: 2 }
    let order = ['first', 'second']
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'playlist_page') return { items: [playlist], next_cursor: null, cached: true }
      if (command === 'playlist_move') {
        order = ['second', 'first']
        return playlist
      }
      if (command === 'playlist_items') return { playlist, next_cursor: null, cached: true, pending_moves: order[0] === 'second', items: order.map((id, position) => ({
        id, position, recording_id: id, recording: { ...recording.recording, id, title: id },
      })) }
      return fallback(command, args)
    })
    await signIn()
    await vi.waitFor(() => expect(mount.querySelector('#playlist-existing button')).not.toBeNull())
    mount.querySelector<HTMLButtonElement>('#playlist-existing button')!.click()
    const move = '[aria-label="Move second up"]'
    await vi.waitFor(() => expect(mount.querySelector(move)).not.toBeNull())
    mount.querySelector<HTMLButtonElement>(move)!.click()
    await vi.waitFor(() => expect(mount.querySelector('main ol li')?.textContent).toContain('second'))
    expect(invoke).toHaveBeenCalledWith('playlist_move', expect.objectContaining({ itemId: 'second', afterItemId: null, cached: true }))
    expect(mount.querySelector('main')?.textContent).toContain('Changes are saved on this device and waiting to sync.')
  })

  it('moves a playlist position after refreshing a conflicting revision', async () => {
    const fallback = vi.mocked(invoke).getMockImplementation()!
    const playlist = { id: 'existing', title: 'Desk Mix', revision: 1, item_count: 2 }
    let order = ['first', 'second']
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'playlist_page') return { items: [playlist], next_cursor: null }
      if (command === 'playlist_items') {
        const { cursor } = args as { cursor: string | null }
        const position = cursor ? 1 : 0
        const id = order[position]
        return {
          playlist: { ...playlist },
          next_cursor: cursor ? null : 'next',
          items: [{
            id, position, recording_id: recording.recording.id,
            recording: { ...recording.recording, title: id },
          }],
        }
      }
      if (command === 'playlist_move') {
        // eslint-disable-next-line prefer-promise-reject-errors -- Tauri rejects with the serialized error code.
        if (++playlist.revision === 2) return Promise.reject('SYNC_CONFLICT')
        order = ['second', 'first']
        return { ...playlist }
      }
      return fallback(command, args)
    })
    await signIn()
    await vi.waitFor(() => expect(mount.querySelector('#playlist-existing button')).not.toBeNull())
    mount.querySelector<HTMLButtonElement>('#playlist-existing button')!.click()
    await vi.waitFor(() => expect(mount.querySelector('main ol li')).not.toBeNull())
    const moveDown = () => mount.querySelector<HTMLButtonElement>('[aria-label="Move first down"]')
    expect(moveDown()?.disabled).toBe(true)
    mount.querySelector<HTMLButtonElement>('#playlist-items-more')!.click()
    await vi.waitFor(() => expect(moveDown()?.disabled).toBe(false))
    moveDown()!.click()
    await vi.waitFor(() => expect(mount.querySelector('main [role=alert]')).not.toBeNull())
    await vi.waitFor(() => expect(moveDown()?.disabled).toBe(false))
    moveDown()!.click()
    await vi.waitFor(() => expect(mount.querySelector('main ol li')?.textContent).toContain('second'))
    expect(moveDown()?.disabled).toBe(true)
    const calls = vi.mocked(invoke).mock.calls.filter(([name]) => name === 'playlist_move')
    expect(calls.map(([, args]) => args)).toEqual([
      { playlistId: playlist.id, itemId: 'first', afterItemId: 'second', baseVersion: 1, operationId: expect.any(String) },
      { playlistId: playlist.id, itemId: 'first', afterItemId: 'second', baseVersion: 2, operationId: expect.any(String) },
    ])
    expect(calls[0]?.[1]).not.toMatchObject({ operationId: (calls[1]?.[1] as { operationId: string }).operationId })
  })

  it('lists private playlists and keeps the original operation when a create is retried', async () => {
    const defaultInvoke = vi.mocked(invoke).getMockImplementation()!
    const initial = { id: 'existing', title: 'Desk Mix', revision: 1, item_count: 2 }
    let attempts = 0
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'playlist_page') return { items: [initial], next_cursor: null }
      if (command === 'playlist_create') {
        if (++attempts === 1) throw new Error('Simulated network failure')
        const { input } = args as { input: { id: string; title: string } }
        return { ...input, revision: 1, item_count: 0 }
      }
      return defaultInvoke(command, args)
    })
    await signIn()
    await vi.waitFor(() => expect(mount.querySelector('#playlist-existing')?.textContent).toContain('Desk Mix'))
    mount.querySelector<HTMLButtonElement>('#library-new-playlist')!.click()
    await nextTick()
    enter('#playlist-title', 'New Mix')
    submit('#library-create-playlist')
    await vi.waitFor(() => expect(mount.querySelector('#library-create-playlist [role=alert]')).not.toBeNull())
    submit('#library-create-playlist')
    await vi.waitFor(() => expect(mount.querySelector('#library-create-playlist')).toBeNull())
    const calls = vi.mocked(invoke).mock.calls.filter(([name]) => name === 'playlist_create')
    expect(calls).toHaveLength(2)
    expect(calls[0]).toEqual(calls[1])
    expect(mount.querySelector('#media-library ul')?.firstElementChild?.textContent).toContain('New Mix')
    mount.querySelector<HTMLButtonElement>('#toggle-media-library')!.click()
    await nextTick()
    expect(mount.querySelector('#media-library [aria-label="New Mix"]')).not.toBeNull()
  })

  it('creates a playlist from the offline library and shows it as pending', async () => {
    let online = false
    const connectivity = vi.spyOn(navigator, 'onLine', 'get').mockImplementation(() => online)
    onTestFinished(() => connectivity.mockRestore())
    const fallback = vi.mocked(invoke).getMockImplementation()!
    let draft: { id: string; title: string; revision: number; item_count: number } | undefined
    let synced = false
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'playlist_page') return { items: synced && draft ? [draft] : [], next_cursor: null, cached: !synced }
      if (command === 'playlist_create') {
        const { input } = args as { input: { id: string; title: string } }
        draft = { ...input, revision: 1, item_count: 0 }
        return { ...draft, creation_status: 'pending' }
      }
      if (command === 'sync_snapshot') { synced = true; return null }
      return fallback(command, args)
    })
    await signIn()
    await vi.waitFor(() => expect(mount.querySelector('#library-reload-playlists')).not.toBeNull())
    mount.querySelector<HTMLButtonElement>('#library-new-playlist')!.click()
    await nextTick()
    enter('#playlist-title', 'Offline Mix')
    submit('#library-create-playlist')
    await vi.waitFor(() => expect(mount.querySelector('#media-library ul')?.textContent).toContain('Offline Mix'))
    expect(invoke).toHaveBeenCalledWith('playlist_create', {
      input: { id: expect.any(String), title: 'Offline Mix' }, operationId: expect.any(String), cached: true,
    })
    expect(mount.querySelector('#media-library ul')?.textContent).toContain('Pending sync')
    online = true
    window.dispatchEvent(new Event('online'))
    await vi.waitFor(() => {
      expect(mount.querySelector('#media-library ul')?.textContent).toContain('Offline Mix')
      expect(mount.querySelector('#media-library ul')?.textContent).not.toContain('Pending sync')
    })
  })

  it('collapses the media library without moving Home, and restores the preference', async () => {
    await signIn()
    const library = '#media-library'
    const toggle = '#toggle-media-library'
    expect(mount.querySelector(`${library} [aria-label="Home"]`)).toBeNull()
    expect(mount.querySelector('header [aria-label="Home"]')).not.toBeNull()
    expect(mount.querySelector(toggle)?.getAttribute('aria-expanded')).toBe('true')
    expect(mount.querySelector(`${library} #library-playlists`)).not.toBeNull()
    expect(mount.querySelector(`${library} #library-albums`)).not.toBeNull()

    mount.querySelector<HTMLButtonElement>(toggle)!.click()
    await nextTick()
    expect(mount.querySelector(toggle)?.getAttribute('aria-expanded')).toBe('false')
    expect(mount.querySelector(`${library} #library-playlists`)).toBeNull()
    expect(mount.querySelector('[data-library-layout]')?.getAttribute('data-library-layout')).toBe('compact')

    app.unmount()
    app = createApp(App).use(createAppI18n('en'))
    app.mount(mount)
    await vi.waitFor(() => expect(mount.querySelector('#auth-username')).not.toBeNull())
    await signIn()
    expect(mount.querySelector(toggle)?.getAttribute('aria-expanded')).toBe('false')
    mount.querySelector<HTMLButtonElement>(`${library} [aria-label="Liked albums"]`)!.click()
    await nextTick()
    expect(mount.querySelector(toggle)?.getAttribute('aria-expanded')).toBe('true')
    expect(mount.querySelector(`${library} #library-playlists`)).toBeNull()
    expect(mount.querySelector(`${library} #library-albums`)).not.toBeNull()
  })

  it('opens a local file, controls native playback and keeps it across pages', async () => {
    const defaultInvoke = vi.mocked(invoke).getMockImplementation()!
    const nativeTrack = { title: 'Local test.wav', state: 'paused', position_ms: 0, duration_ms: 9000, can_seek: true, volume: 0.6 }
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'audio_open') return nativeTrack
      if (command === 'audio_control') {
        const { action } = args as { action: { kind: string; position_ms?: number } }
        if (action.kind === 'play') return { ...nativeTrack, state: 'playing' }
        if (action.kind === 'seek') return { ...nativeTrack, state: 'playing', position_ms: action.position_ms }
        return nativeTrack
      }
      return defaultInvoke(command, args)
    })
    await signIn()
    await vi.waitFor(() => expect(mount.querySelector('#audio-open')).not.toBeNull())
    mount.querySelector<HTMLButtonElement>('#audio-open')!.click()
    await vi.waitFor(() => expect(mount.querySelector('#local-player')?.textContent).toContain('Local test.wav'))
    mount.querySelector<HTMLButtonElement>('[aria-label="Play"]')!.click()
    await vi.waitFor(() => expect(mount.querySelector('[aria-label="Pause"]')).not.toBeNull())
    const slider = mount.querySelector<HTMLInputElement>('#audio-position')!
    slider.value = '3000'
    slider.dispatchEvent(new Event('change', { bubbles: true }))
    await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith('audio_control', { action: { kind: 'seek', position_ms: 3000 } }))
    mount.querySelector<HTMLButtonElement>('#open-settings')!.click()
    await nextTick()
    expect(mount.querySelector('#local-player')?.textContent).toContain('Local test.wav')
    expect(invoke).not.toHaveBeenCalledWith('audio_control', { action: { kind: 'stop' } })
  })

  it('opens the local file for a queued recording by catalogue ID', async () => {
    const defaultInvoke = vi.mocked(invoke).getMockImplementation()!
    const local = { title: 'Moonlit.wav', state: 'paused', position_ms: 0, duration_ms: 9000, can_seek: true, volume: 0.6 }
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'catalog_page') return { items: [recording], next_cursor: null }
      if (command === 'audio_open') return local
      return defaultInvoke(command, args)
    })
    await signIn()
    const add = '[aria-label="Add Moonlit Signal to queue"]'
    await vi.waitFor(() => expect(mount.querySelector(add)).not.toBeNull())
    mount.querySelector<HTMLButtonElement>(add)!.click()
    const open = '#playback-panel [aria-label="Open local file for Moonlit Signal"]'
    await vi.waitFor(() => expect(mount.querySelector(open)).not.toBeNull())
    mount.querySelector<HTMLButtonElement>(open)!.click()
    await vi.waitFor(() => expect(mount.querySelector('#local-player')?.textContent).toContain(local.title))
    expect(invoke).toHaveBeenCalledWith('audio_open', { recordingId: recording.recording.id })
  })

  it('shows recent recordings and filters and paginates server search results', async () => {
    const defaultInvoke = vi.mocked(invoke).getMockImplementation()!
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command !== 'catalog_page') return defaultInvoke(command, args)
      const { view, cursor } = args as { view: { kind: string; filter?: string }; cursor: string | null }
      if (view.kind === 'recent') return { items: [recording], next_cursor: null }
      if (view.filter === 'artist') {
        return { items: [{ kind: 'artist', artist: recording.recording.artists[0] }], next_cursor: null }
      }
      return cursor
        ? { items: [{ ...recording, recording: { ...recording.recording, id: 'another', title: 'Moon at Dawn' } }], next_cursor: null }
        : { items: [recording], next_cursor: 'search-cursor' }
    })
    await signIn()
    await vi.waitFor(() => expect(mount.querySelector('main')?.textContent).toContain('Moonlit Signal'))
    enter('#catalog-query', 'moon')
    submit('#catalog-search')
    await vi.waitFor(() => expect(mount.querySelector('#catalog-more')).not.toBeNull())
    mount.querySelector<HTMLButtonElement>('#catalog-more')!.click()
    await vi.waitFor(() => expect(mount.querySelector('main')?.textContent).toContain('Moon at Dawn'))
    expect(invoke).toHaveBeenCalledWith('catalog_page', { view: { kind: 'search', query: 'moon' }, cursor: 'search-cursor' })
    mount.querySelector<HTMLButtonElement>('[data-catalog-filter=artist]')!.click()
    await vi.waitFor(() => expect(mount.querySelector('main')?.textContent).toContain('Meadow Lines'))
    expect(mount.querySelector('main')?.textContent).not.toContain('Moonlit Signal')
    expect(invoke).toHaveBeenCalledWith('catalog_page', { view: { kind: 'search', query: 'moon', filter: 'artist' }, cursor: null })
  })

  it('shows cached reports for other devices on a recording without putting them in the queue', async () => {
    const defaultInvoke = vi.mocked(invoke).getMockImplementation()!
    const reports = [
      { device_id: android.id, state: 'available', updated_at: '2026-12-03T00:00:00Z' },
      { device_id: 'bbc8bd7d-2cab-45a1-9aff-660da64ddd49', state: 'removed', updated_at: '2026-12-02T00:00:00Z' },
    ]
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'catalog_page') return { items: [{ ...recording, device_reports: reports }], next_cursor: null, cached: true }
      return defaultInvoke(command, args)
    })
    await signIn()
    await vi.waitFor(() => expect(mount.querySelector('main details summary')?.textContent).toContain('File reports from other devices'))
    const details = mount.querySelector<HTMLDetailsElement>('main details')!
    expect(details.open).toBe(false)
    expect(details.textContent).toContain(android.id)
    expect(details.textContent).toContain('File available')
    expect(details.textContent).toContain('File removed')
    expect(Array.from(details.querySelectorAll('time'), (time) => time.dateTime)).toEqual(reports.map((report) => report.updated_at))
    mount.querySelector<HTMLButtonElement>('[aria-label="Add Moonlit Signal to queue"]')!.click()
    await nextTick()
    expect(mount.querySelector('#playback-panel')?.textContent).toContain('Moonlit Signal')
    expect(mount.querySelector('#playback-panel details')).toBeNull()
    expect(JSON.stringify(localStorage)).not.toContain('device_reports')
  })

  it('queues an offline like and removes it from the liked list when unliked', async () => {
    const connectivity = vi.spyOn(navigator, 'onLine', 'get').mockReturnValue(false)
    onTestFinished(() => { connectivity.mockRestore() })
    const fallback = vi.mocked(invoke).getMockImplementation()!
    let liked = false
    let edited = false
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'catalog_page') {
        const view = (args as { view: { kind: string } }).view
        const item = { ...recording, recording: { ...recording.recording, like: { active: liked, pending: liked, conflict: false } } }
        return { items: view.kind === 'liked' && !liked ? [] : [item], next_cursor: null, cached: true, likes_pending: view.kind === 'liked' && edited }
      }
      if (command === 'set_liked') {
        liked = (args as { active: boolean }).active
        edited = true
        return null
      }
      return fallback(command, args)
    })
    await signIn()
    const heart = '[aria-label="Like Moonlit Signal"]'
    await vi.waitFor(() => expect(mount.querySelector(heart)).not.toBeNull())
    mount.querySelector<HTMLButtonElement>(heart)!.click()
    await vi.waitFor(() => expect(mount.querySelector(heart)?.getAttribute('aria-pressed')).toBe('true'))
    expect(mount.querySelector('main')?.textContent).toContain('Waiting to sync')
    expect(invoke).toHaveBeenCalledWith('set_liked', expect.objectContaining({ recordingId: recording.recording.id, active: true }))
    mount.querySelector<HTMLButtonElement>('#library-liked-tracks')!.click()
    await nextTick()
    await vi.waitFor(() => expect(mount.querySelector(heart)?.getAttribute('aria-pressed')).toBe('true'))
    mount.querySelector<HTMLButtonElement>(heart)!.click()
    await vi.waitFor(() => expect(mount.querySelector('main')?.textContent).toContain('No liked tracks yet.'))
    expect(mount.querySelector('main')?.textContent).toContain('Like changes are waiting to sync.')
    expect(invoke).toHaveBeenCalledWith('set_liked', expect.objectContaining({ recordingId: recording.recording.id, active: false }))
    expect(invoke).not.toHaveBeenCalledWith('sync_snapshot', expect.anything())
  })

  it('opens liked tracks from the compact and expanded library', async () => {
    const fallback = vi.mocked(invoke).getMockImplementation()!
    const readLikes = vi.fn()
      .mockRejectedValueOnce('SERVER_UNREACHABLE')
      .mockResolvedValueOnce({ items: [recording], next_cursor: null, cached: true })
      .mockResolvedValueOnce({ items: [], next_cursor: null, cached: true })
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'catalog_page' && (args as { view: { kind: string } }).view.kind === 'liked') return readLikes()
      return fallback(command, args)
    })
    await signIn()
    mount.querySelector<HTMLButtonElement>('#toggle-media-library')!.click()
    await nextTick()
    mount.querySelector<HTMLButtonElement>('#library-liked-tracks')!.click()
    await vi.waitFor(() => expect(mount.querySelector('main')?.textContent).toContain('Moonlit Signal'))
    expect(mount.querySelector('main h1')?.textContent?.trim()).toBe('Liked tracks')
    expect(mount.querySelector('main')?.textContent).toContain('Showing the local copy.')
    expect(readLikes).toHaveBeenCalledTimes(2)
    expect(invoke).toHaveBeenCalledWith('sync_snapshot', expect.anything())

    mount.querySelector<HTMLButtonElement>('#toggle-media-library')!.click()
    await nextTick()
    mount.querySelector<HTMLButtonElement>('#library-liked-tracks')!.click()
    await vi.waitFor(() => expect(mount.querySelector('main')?.textContent).toContain('No liked tracks yet.'))
    expect(mount.querySelector('main')?.textContent).not.toContain('Moonlit Signal')
  })

  it('labels cached recordings and restarts paging when the local copy changes', async () => {
    const defaultInvoke = vi.mocked(invoke).getMockImplementation()!
    const latest = { ...recording, recording: { ...recording.recording, id: 'latest', title: 'Moon at Dawn' } }
    let updated = false
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command !== 'catalog_page') return defaultInvoke(command, args)
      const { cursor } = args as { cursor: string | null }
      if (cursor) {
        updated = true
        // eslint-disable-next-line prefer-promise-reject-errors -- Tauri rejects with the serialized error code.
        return Promise.reject('SYNC_CONFLICT')
      }
      return updated
        ? { items: [latest], next_cursor: null, cached: true }
        : { items: [recording], next_cursor: 'catalog-cache:old', cached: true }
    })
    await signIn()
    await vi.waitFor(() => expect(mount.querySelector('main')?.textContent).toContain('Showing the local copy.'))
    expect(mount.querySelector('main')?.textContent).toContain('Moonlit Signal')
    mount.querySelector<HTMLButtonElement>('#catalog-more')!.click()
    await vi.waitFor(() => expect(mount.querySelector('main')?.textContent).toContain('Moon at Dawn'))
    expect(mount.querySelector('main')?.textContent).not.toContain('Moonlit Signal')
  })

  it('ignores a late response from a superseded search', async () => {
    const defaultInvoke = vi.mocked(invoke).getMockImplementation()!
    let finishFirst!: (result: unknown) => void
    const first = new Promise((resolve) => { finishFirst = resolve })
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command !== 'catalog_page') return defaultInvoke(command, args)
      const { view } = args as { view: { query?: string } }
      return view.query === 'first' ? first : { items: [], next_cursor: null }
    })
    await signIn()
    enter('#catalog-query', 'first')
    submit('#catalog-search')
    enter('#catalog-query', 'second')
    submit('#catalog-search')
    await vi.waitFor(() => expect(mount.querySelector('main')?.textContent).toContain('No matches'))
    finishFirst({ items: [recording], next_cursor: null })
    await new Promise((resolve) => setTimeout(resolve, 0))
    expect(mount.querySelector('main')?.textContent).not.toContain('Moonlit Signal')
  })

  it('keeps an ordered queue across navigation and reopen, separate from recently played', async () => {
    const defaultInvoke = vi.mocked(invoke).getMockImplementation()!
    const another = { ...recording, recording: { ...recording.recording, id: 'another', title: 'Moon at Dawn' } }
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'catalog_page') return { items: [recording, another], next_cursor: null }
      return defaultInvoke(command, args)
    })
    await signIn()
    const first = '[aria-label="Add Moonlit Signal to queue"]'
    const second = '[aria-label="Add Moon at Dawn to queue"]'
    await vi.waitFor(() => expect(mount.querySelector(first)).not.toBeNull())
    mount.querySelector<HTMLButtonElement>(first)!.click()
    mount.querySelector<HTMLButtonElement>(second)!.click()
    await nextTick()
    mount.querySelector<HTMLButtonElement>('[aria-label="Move Moon at Dawn up"]')!.click()
    await nextTick()
    const queue = '#playback-panel ul'
    expect(mount.querySelector(queue)?.firstElementChild?.textContent).toContain('Moon at Dawn')
    mount.querySelector<HTMLButtonElement>('#open-settings')!.click()
    await nextTick()
    expect(mount.querySelector(queue)?.children).toHaveLength(2)
    mount.querySelector<HTMLButtonElement>('#recent-tab')!.click()
    await nextTick()
    expect(mount.querySelector('#playback-panel')?.textContent).toContain('Nothing played recently')
    expect(mount.querySelector(queue)).toBeNull()

    app.unmount()
    history.replaceState(null, '', location.pathname)
    app = createApp(App).use(createAppI18n('en'))
    app.mount(mount)
    await vi.waitFor(() => expect(mount.querySelector('#auth-username')).not.toBeNull())
    await signIn()
    expect(mount.querySelector(queue)?.firstElementChild?.textContent).toContain('Moon at Dawn')
    mount.querySelector<HTMLButtonElement>('[aria-label="Remove Moonlit Signal from queue"]')!.click()
    await nextTick()
    expect(mount.querySelector(queue)?.children).toHaveLength(1)

    app.unmount()
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'auth_connect') return { ...user, id: 'another-user', username: 'Another listener' }
      return defaultInvoke(command, args)
    })
    app = createApp(App).use(createAppI18n('en'))
    app.mount(mount)
    await vi.waitFor(() => expect(mount.querySelector('#auth-username')).not.toBeNull())
    await signIn()
    expect(mount.querySelector(queue)).toBeNull()
  })
})
