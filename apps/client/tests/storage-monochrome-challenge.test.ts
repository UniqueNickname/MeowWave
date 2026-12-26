import type { QueuedDownload } from '../src/shared/platform/downloads'
import { invoke } from '@tauri-apps/api/core'
import { expect, it, vi } from 'vitest'
import { mount, signIn } from './support/authHarness'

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
