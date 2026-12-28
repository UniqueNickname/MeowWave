import { invoke } from '@tauri-apps/api/core'
import { describe, expect, it, vi } from 'vitest'
import { mount, openAccountSettings, signIn, user } from './support/authHarness'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn(), isTauri: () => true }))

async function click(selector: string) {
  await vi.waitFor(() => expect(mount.querySelector(selector)).not.toBeNull())
  mount.querySelector<HTMLButtonElement>(selector)!.click()
}

describe('settings directory', () => {
  it('does not expose Crawlora credentials in the settings UI', async () => {
    await signIn()
    await click('#open-settings')
    await click('#open-general-settings')
    await vi.waitFor(() => expect(mount.querySelector('#locale')).not.toBeNull())
    expect(mount.querySelector('#crawlora-api-key')).toBeNull()
    expect(mount.textContent).not.toContain('Crawlora')
    expect(vi.mocked(invoke).mock.calls.some(([command]) => command === 'crawlora_key')).toBe(false)
  })

  it('shows settings pages for a normal user without granting storage access', async () => {
    await signIn()
    await click('#open-settings')
    await vi.waitFor(() => expect(mount.querySelector('#open-general-settings')).not.toBeNull())
    expect(mount.querySelector('#open-storage-settings')).toBeNull()
    expect(mount.querySelector('#open-import')?.textContent).toContain('Transfer music')
    expect(mount.querySelector('#locale')).toBeNull()
    await click('#open-general-settings')
    await vi.waitFor(() => expect(mount.querySelector('#locale')).not.toBeNull())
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
    expect(mount.textContent).toContain('Listening alone does not queue files')
    expect(mount.textContent).toContain('Verified files')
    expect(mount.querySelector('#storage-auto-fill')?.getAttribute('aria-checked')).toBe('false')
    expect(mount.querySelector('#storage-save-policy')).toBeNull()
    await click('#storage-auto-fill')
    await vi.waitFor(() => expect(mount.querySelector('#storage-save-policy')).not.toBeNull())
    expect(invoke).not.toHaveBeenCalledWith('storage_admin_policy', expect.anything())
    expect(invoke).toHaveBeenCalledWith('storage_admin_overview')
    await click('#settings-directory-back')
    await vi.waitFor(() => expect(location.hash).toBe('#/settings'))
  })

  it('removes a shared task without deleting files', async () => {
    const fallback = vi.mocked(invoke).getMockImplementation()!
    let removed = false
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'auth_connect') return { ...user, role: 'admin' }
      if (command === 'storage_admin_overview') return {
        policy: { auto_fill_enabled: true, disk_budget_bytes: 80000000000, max_concurrent_jobs: 1, revision: 1 },
        nodes: { items: [] },
        queue: {
          counts: { queued: removed ? 0 : 1, running: 0, retry: 0, failed: 0, completed: 0, cancelled: removed ? 1 : 0 },
          items: [{ id: 'job', title: 'Moonlit Signal', kind: 'resolve', status: removed ? 'cancelled' : 'queued', attempt: 0, error_code: removed ? 'OWNER_CANCELLED' : null }],
          batches: [],
          inventory: [],
        },
      }
      if (command === 'storage_admin_cancel_job') {
        removed = true
        return { changed: true }
      }
      return fallback(command, args)
    })
    await signIn()
    await click('#open-settings')
    await click('#open-storage-settings')
    await vi.waitFor(() => expect(mount.textContent).toContain('Moonlit Signal'))
    expect(mount.textContent).not.toContain('Free shared storage space')
    const button = Array.from(mount.querySelectorAll('button')).find(item => item.textContent?.trim() === 'Remove from queue')!
    button.click()
    await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith('storage_admin_cancel_job', { jobId: 'job' }))
    const active = Array.from(mount.querySelectorAll('button')).find(item => item.textContent?.trim() === 'Active and failed')!
    await vi.waitFor(() => expect(mount.textContent).toContain('Cancelled'))
    expect(mount.textContent).toContain('Moonlit Signal')
    active.click()
    await vi.waitFor(() => expect(mount.textContent).not.toContain('Moonlit Signal'))
    expect(invoke).not.toHaveBeenCalledWith('storage_admin_delete_object', expect.anything())
  })

  it('offers an explicit retry for a parked Storage job without an error or retry date', async () => {
    const fallback = vi.mocked(invoke).getMockImplementation()!
    let restarted = false
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'auth_connect') return { ...user, role: 'admin' }
      if (command === 'storage_admin_overview') return {
        policy: { auto_fill_enabled: true, disk_budget_bytes: 80000000000, max_concurrent_jobs: 1, revision: 1 },
        nodes: { items: [] },
        queue: {
          counts: { queued: restarted ? 1 : 0, running: 0, retry: restarted ? 0 : 1, failed: 0, completed: 0, cancelled: 0 },
          items: [{ id: 'parked', title: 'Parked track', kind: 'audio', status: restarted ? 'queued' : 'retry', attempt: 2, next_attempt_at: 0, error_code: restarted ? null : 'WAITING_FOR_SOURCE' }],
          batches: [], inventory: [],
        },
      }
      if (command === 'storage_admin_retry') {
        restarted = true
        return { changed: true }
      }
      return fallback(command, args)
    })
    await signIn()
    await click('#open-settings')
    await click('#open-storage-settings')
    const row = () => [...mount.querySelectorAll('li')].find(item => item.textContent?.includes('Parked track'))
    await vi.waitFor(() => expect(row()?.textContent).toContain('Waiting for a source'))
    expect(row()?.textContent).not.toContain('Next retry')
    expect(row()?.textContent).toContain('No usable source or verified local copy yet')
    const retry = [...(row()?.querySelectorAll('button') ?? [])].find(item => item.textContent?.trim() === 'Retry job')
    expect(retry).not.toBeUndefined()
    retry?.click()
    await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith('storage_admin_retry', { jobId: 'parked' }))
    await vi.waitFor(() => expect(row()?.textContent).not.toContain('Waiting for a source'))
  })

  it('removes only a disconnected storage node after confirmation', async () => {
    const fallback = vi.mocked(invoke).getMockImplementation()!
    const nodeId = '98aa7563-af80-46c9-b3c1-8c72dd31bb30'
    let removed = false
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'auth_connect') return { ...user, role: 'admin' }
      if (command === 'storage_admin_overview') return {
        policy: { auto_fill_enabled: true, disk_budget_bytes: 80000000000, max_concurrent_jobs: 1, revision: 1 },
        nodes: { items: [
          ...(!removed ? [{ id: nodeId, endpoint: 'https://old.example', enabled: false, online: false, disk_total_bytes: null, disk_free_bytes: null }] : []),
          { id: 'active', endpoint: 'https://active.example', enabled: true, online: true, disk_total_bytes: null, disk_free_bytes: null },
        ] },
        queue: { counts: { queued: 0, running: 0, retry: 0, failed: 0, completed: 0, cancelled: 0 }, items: [], batches: [], inventory: [] },
      }
      if (command === 'storage_admin_forget') {
        removed = true
        return null
      }
      return fallback(command, args)
    })
    await signIn()
    await click('#open-settings')
    await click('#open-storage-settings')
    const buttons = () => Array.from(mount.querySelectorAll('button')).filter(item => item.textContent?.trim() === 'Remove device')
    await vi.waitFor(() => expect(buttons()).toHaveLength(1))
    buttons()[0]!.click()
    await vi.waitFor(() => expect(mount.textContent).toContain('Its files remain on disk'))
    expect(invoke).not.toHaveBeenCalledWith('storage_admin_forget', expect.anything())
    buttons()[0]!.click()
    await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith('storage_admin_forget', { nodeId }))
    await vi.waitFor(() => expect(mount.textContent).not.toContain('https://old.example'))
    expect(mount.textContent).toContain('https://active.example')
    expect(buttons()).toHaveLength(0)
  })

  it('shows worker diagnostics, free capacity and absent capability data', async () => {
    const fallback = vi.mocked(invoke).getMockImplementation()!
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'auth_connect') return { ...user, role: 'admin' }
      if (command === 'storage_admin_overview') return {
        policy: { auto_fill_enabled: true, disk_budget_bytes: 80000000000, max_concurrent_jobs: 3, revision: 1 },
        nodes: { items: [
          { id: 'worker', endpoint: 'https://worker.example', display_name: 'Worker One', role: 'external',
            enabled: true, online: true, disk_total_bytes: null, disk_free_bytes: null,
            preferred: true, max_concurrent_jobs: 2, active_jobs: 1, free_slots: 1,
            active_job_details: [{ id: 'job', kind: 'audio', title: 'Moonlit Signal' }],
            last_heartbeat: Date.UTC(2026, 11, 25, 12, 0), last_error_code: 'NETWORK',
            capabilities: { platform: 'linux', architecture: 'aarch64', version: '0.1.0',
              ffmpeg: true, ffprobe: false, ytdlp: true, flacora: false, sources: ['youtube'] } },
          { id: 'offline', endpoint: 'https://offline.example', display_name: 'Worker Two', role: 'builtin',
            enabled: true, online: false, disk_total_bytes: null, disk_free_bytes: null,
            preferred: false, max_concurrent_jobs: null, active_jobs: 0, free_slots: 0,
            active_job_details: [], last_heartbeat: null, last_error_code: null, capabilities: null },
        ] },
        queue: { counts: { queued: 0, running: 1, retry: 0, failed: 0, completed: 0, cancelled: 0 }, items: [], batches: [], inventory: [] },
      }
      return fallback(command, args)
    })
    await signIn()
    await click('#open-settings')
    await click('#open-storage-settings')
    await vi.waitFor(() => expect(mount.textContent).toContain('Worker One'))
    const items = Array.from(mount.querySelectorAll('li'))
    const worker = items.find(item => item.textContent?.includes('Worker One'))?.textContent
    expect(worker).toContain('External loader')
    expect(worker).toContain('Platform: linux · Architecture: aarch64')
    expect(worker).toContain('Worker version: 0.1.0')
    expect(worker).toContain('Sources: youtube')
    expect(worker).toContain('FFmpeg: available')
    expect(worker).toContain('FFprobe: unavailable')
    expect(worker).toContain('yt-dlp: available')
    expect(worker).toContain('Flacora: unavailable')
    expect(worker).toContain('Active jobs: 1 · Free slots: 1')
    expect(worker).toContain('Current jobs: Moonlit Signal')
    expect(worker).toContain('Last activity:')
    expect(worker).not.toContain('Last activity: not reported')
    expect(worker).toContain('Last reported error: NETWORK')
    const offline = items.find(item => item.textContent?.includes('Worker Two'))?.textContent
    expect(offline).toContain('Sources: not reported')
    expect(offline).toContain('FFmpeg: not reported')
    expect(offline).toContain('Active jobs: 0 · Free slots: 0')
    expect(offline).toContain('Last activity: not reported')
    expect(offline).toContain('Last reported error: none')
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
