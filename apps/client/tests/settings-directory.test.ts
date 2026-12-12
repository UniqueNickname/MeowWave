import { invoke } from '@tauri-apps/api/core'
import { describe, expect, it, vi } from 'vitest'
import { enter, mount, openAccountSettings, signIn, user } from './support/authHarness'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn(), isTauri: () => true }))

async function click(selector: string) {
  await vi.waitFor(() => expect(mount.querySelector(selector)).not.toBeNull())
  mount.querySelector<HTMLButtonElement>(selector)!.click()
}

describe('settings directory', () => {
  it('shows settings pages for a normal user without granting storage access', async () => {
    await signIn()
    await click('#open-settings')
    await vi.waitFor(() => expect(mount.querySelector('#open-general-settings')).not.toBeNull())
    expect(mount.querySelector('#open-storage-settings')).toBeNull()
    expect(mount.querySelector('#open-import')?.textContent).toContain('Transfer music')
    expect(mount.querySelector('#theme')).toBeNull()
    await click('#open-general-settings')
    await vi.waitFor(() => expect(mount.querySelector('#theme')).not.toBeNull())
    expect(location.hash).toBe('#/settings/general')
    history.pushState(null, '', '#/settings/storage')
    window.dispatchEvent(new Event('popstate'))
    await vi.waitFor(() => expect(location.hash).toBe('#/settings'))
    expect(mount.querySelector('#storage-node-id')).toBeNull()
    expect(invoke).not.toHaveBeenCalledWith('storage_admin_overview')
  })

  it('opens the dedicated storage page only for an active admin and preserves server authorization', async () => {
    const fallback = vi.mocked(invoke).getMockImplementation()!
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'auth_connect') return { ...user, role: 'admin' }
      if (command === 'storage_admin_overview') return {
        policy: { auto_fill_enabled: false, disk_budget_bytes: 80000000000, max_concurrent_jobs: 1, revision: 1 },
        nodes: { items: [] },
        queue: { counts: { queued: 0, running: 0, retry: 0, failed: 0, completed: 0, cancelled: 0 }, items: [], batches: [], inventory: [] },
      }
      return fallback(command, args)
    })
    await signIn()
    await openAccountSettings()
    expect(mount.querySelector('#storage-node-id')).toBeNull()
    expect(invoke).not.toHaveBeenCalledWith('storage_admin_overview')
    await click('#open-settings')
    await click('#open-storage-settings')
    await vi.waitFor(() => expect(mount.querySelector('#storage-node-id')).not.toBeNull())
    expect(location.hash).toBe('#/settings/storage')
    expect(mount.textContent).not.toContain('Schedule missing objects')
    expect(mount.textContent).not.toContain('Manual batch')
    expect(mount.textContent).toContain('queued automatically')
    expect(mount.textContent).toContain('Verified files')
    expect(mount.querySelector('#storage-auto-fill')?.getAttribute('aria-checked')).toBe('false')
    expect(mount.querySelector('#storage-save-policy')).toBeNull()
    await click('#storage-auto-fill')
    await vi.waitFor(() => expect(mount.querySelector('#storage-save-policy')).not.toBeNull())
    expect(invoke).not.toHaveBeenCalledWith('storage_admin_policy', expect.anything())
    expect(invoke).toHaveBeenCalledWith('storage_admin_overview')
    await click('#settings-directory-back')
    expect(location.hash).toBe('#/settings')
  })

  it('shows catalogue names and requires explicit confirmation to remove a shared copy', async () => {
    const fallback = vi.mocked(invoke).getMockImplementation()!
    const digest = 'a'.repeat(64)
    const nodeId = '98aa7563-af80-46c9-b3c1-8c72dd31bb30'
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'auth_connect') return { ...user, role: 'admin' }
      if (command === 'storage_admin_overview') return {
        policy: { auto_fill_enabled: true, disk_budget_bytes: 80000000000, max_concurrent_jobs: 1, revision: 1 },
        nodes: { items: [{ id: nodeId, endpoint: 'https://storage.example', enabled: true, online: true, disk_total_bytes: 1000000000, disk_free_bytes: 500000000 }] },
        queue: {
          counts: { queued: 0, running: 0, retry: 0, failed: 0, completed: 0, cancelled: 0 },
          items: [],
          batches: [],
          inventory: [{ node_id: nodeId, ready: 1, ready_bytes: 9700000, pending: 0, missing: 0, corrupt: 0 }],
          deletion_candidates: [{ node_id: nodeId, object_key: digest, size_bytes: 9700000, references: 1, status: 'ready', title: 'Moonlit Signal', media_kind: 'audio' }],
        },
      }
      if (command === 'storage_admin_delete_object') return { changed: true }
      return fallback(command, args)
    })
    await signIn()
    await click('#open-settings')
    await click('#open-storage-settings')
    await vi.waitFor(() => expect(mount.querySelector('#storage-shared-files')).not.toBeNull())
    const details = mount.querySelector('#storage-shared-files')!.parentElement as HTMLDetailsElement
    expect(details.open).toBe(false)
    details.open = true
    expect(details.textContent).toContain('Moonlit Signal')
    expect(details.textContent).toContain('9.7 MB')
    expect(details.querySelector('details')?.open).toBe(false)
    details.querySelector<HTMLButtonElement>('button')!.click()
    await vi.waitFor(() => expect(details.querySelector('#storage-delete-confirm')).not.toBeNull())
    const confirm = details.querySelector<HTMLButtonElement>('button[type="submit"]')!
    expect(confirm.disabled).toBe(true)
    expect(invoke).not.toHaveBeenCalledWith('storage_admin_delete_object', expect.anything())
    enter('#storage-delete-confirm', digest)
    await vi.waitFor(() => expect(confirm.disabled).toBe(false))
    confirm.click()
    await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith('storage_admin_delete_object', {
      nodeId, objectKey: digest, sizeBytes: 9700000, references: 1,
    }))
  })

  it('opens a menu without navigating and signs out directly from it', async () => {
    await signIn()
    const original = location.hash
    await click('#open-account')
    await vi.waitFor(() => expect(mount.querySelector('[role="menu"]')?.textContent).toContain('Listener'))
    expect(location.hash).toBe(original)
    await click('[role="menuitem"][aria-label="Sign out"]')
    await vi.waitFor(() => expect(mount.querySelector('#auth-username')).not.toBeNull())
    expect(invoke).toHaveBeenCalledWith('auth_logout')
  })

  it('does not render storage controls when the server rejects an admin', async () => {
    const fallback = vi.mocked(invoke).getMockImplementation()!
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'auth_connect') return { ...user, role: 'admin' }
      if (command === 'storage_admin_overview') return null
      return fallback(command, args)
    })
    await signIn()
    await click('#open-settings')
    await click('#open-storage-settings')
    await vi.waitFor(() => expect(mount.querySelector('main [role="alert"]')?.textContent).toContain('server owner'))
    expect(mount.querySelector('#storage-node-id')).toBeNull()
  })
})
