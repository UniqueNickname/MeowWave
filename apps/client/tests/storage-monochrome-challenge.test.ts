import type { QueuedDownload } from '../src/shared/platform/downloads'
import { invoke } from '@tauri-apps/api/core'
import { expect, it, vi } from 'vitest'
import { mount, mountApp, signIn, unmountApp, user } from './support/authHarness'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn(), isTauri: () => true }))

it('opens the interactive challenge outside Downloads only for Monochrome and does not reopen on polling', async () => {
  const fallback = vi.mocked(invoke).getMockImplementation()!
  const row: QueuedDownload = {
    operation_id: 'download-1', recording_id: 'recording-1', title: 'Synthetic track',
    phase: 'retry', error: 'EXTERNAL_PROVIDER_AUTHENTICATION_REQUIRED',
  }
  let rows = [row]
  const authorize = vi.fn(async () => { throw new Error('PROVIDER_AUTHENTICATION_REQUIRED') })
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === 'download_status') return null
    if (command === 'download_list') return []
    if (command === 'download_queue') return rows
    if (command === 'monochrome_authorize_storage') return authorize()
    return fallback(command, args)
  })
  await signIn()
  const queueReads = () => vi.mocked(invoke).mock.calls.filter(([command]) => command === 'download_queue').length
  await vi.waitFor(() => expect(queueReads()).toBeGreaterThan(0))
  expect(mount.querySelector('#downloads-panel')).toBeNull()
  expect(authorize).not.toHaveBeenCalled()

  rows = [{ ...row, error: 'MONOCHROME_AUTH_REQUIRED' }]
  await vi.waitFor(() => expect(authorize).toHaveBeenCalledTimes(1), { timeout: 6000 })
  expect(mount.querySelector('#downloads-panel')).toBeNull()
  const after = queueReads()
  await vi.waitFor(() => expect(queueReads()).toBeGreaterThan(after), { timeout: 6000 })
  expect(authorize).toHaveBeenCalledTimes(1)

  mount.querySelector<HTMLButtonElement>('#open-downloads')!.click()
  await vi.waitFor(() => expect(mount.querySelector('#downloads-panel')?.textContent).toContain('Monochrome requires authentication.'))
  expect(mount.querySelector('#downloads-panel')?.textContent).not.toContain('Authorize Monochrome for Storage')
  expect(authorize).toHaveBeenCalledTimes(1)

  mount.querySelector<HTMLButtonElement>('#downloads-panel [aria-label="Retry download"]')!.click()
  await vi.waitFor(() => expect(authorize).toHaveBeenCalledTimes(2))
  rows = [{ ...row, operation_id: 'download-2', recording_id: 'recording-2', error: 'MONOCHROME_AUTH_REQUIRED' }]
  await vi.waitFor(() => expect(authorize).toHaveBeenCalledTimes(3), { timeout: 6000 })
}, 22000)

it('offers one challenge for a batch of background jobs across polls, retry transitions and dismissal', async () => {
  const fallback = vi.mocked(invoke).getMockImplementation()!
  const job = { id: 'job-1', status: 'retry', error_code: 'MONOCHROME_AUTH_REQUIRED' }
  let items = [{ ...job, error_code: 'AUTH_REQUIRED' }, { ...job, id: 'past', status: 'completed' }]
  const overview = vi.fn(async () => ({ queue: { items } }))
  const authorize = vi.fn(async () => { throw new Error('PROVIDER_AUTHENTICATION_REQUIRED') })
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === 'auth_connect') return { ...user, role: 'admin', desktop_authorized: true }
    if (command === 'storage_admin_overview') return overview()
    if (command === 'monochrome_authorize_storage') return authorize()
    if (command === 'download_queue') return []
    return fallback(command, args)
  })
  vi.useFakeTimers({ toFake: ['setInterval', 'clearInterval', 'setTimeout', 'clearTimeout'] })
  try {
    await signIn()
    await vi.waitFor(() => expect(overview).toHaveBeenCalled())
    expect(authorize).not.toHaveBeenCalled()
    items = [job, { ...job, id: 'job-2', status: 'failed' }]
    await vi.advanceTimersByTimeAsync(10_000)
    expect(authorize).toHaveBeenCalledTimes(1)
    items = [{ ...job, status: 'running' }]
    await vi.advanceTimersByTimeAsync(10_000)
    items = [job]
    await vi.advanceTimersByTimeAsync(30_000)
    expect(overview.mock.calls.length).toBeGreaterThanOrEqual(6)
    expect(authorize).toHaveBeenCalledTimes(1)
    items = [{ ...job, id: 'job-3' }]
    await vi.advanceTimersByTimeAsync(10_000)
    expect(authorize).toHaveBeenCalledTimes(2)
  } finally {
    vi.useRealTimers()
  }
})

it.each([
  ['user', true, 'windows'],
  ['admin', false, 'windows'],
  ['admin', undefined, 'windows'],
  ['admin', true, 'android'],
] as const)('does not poll Storage for %s with trust %s on %s', async (role, trusted, platform) => {
  const fallback = vi.mocked(invoke).getMockImplementation()!
  unmountApp()
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === 'auth_connect') return { ...user, role, desktop_authorized: trusted }
    if (command === 'native_runtime') return { platform, capabilities: { secure_credentials: true, downloads: true } }
    return fallback(command, args)
  })
  mountApp()
  await vi.waitFor(() => expect(mount.querySelector('#auth-username')).not.toBeNull())
  await signIn()
  expect(invoke).not.toHaveBeenCalledWith('storage_admin_overview')
})
