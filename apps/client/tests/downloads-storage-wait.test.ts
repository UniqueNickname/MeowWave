import type { DownloadStatus, QueuedDownload } from '../src/shared/platform/downloads'
import { invoke } from '@tauri-apps/api/core'
import { expect, it, vi } from 'vitest'
import { mount, signIn } from './support/authHarness'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn(), isTauri: () => true }))

it('keeps Storage waits pending, shows real provider stages, and suppresses zero byte progress', async () => {
  const fallback = vi.mocked(invoke).getMockImplementation()!
  let active: DownloadStatus = {
    recording_id: 'active', phase: 'waiting', bytes: 0, error: null,
    attempt: { kind: 'storage' },
  }
  let queued: QueuedDownload[] = [{
    operation_id: 'server-wait', recording_id: 'next', title: 'Storage pending',
    phase: 'retry', error: 'DOWNLOAD_STORAGE_WAITING',
  }]
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === 'download_status') return active
    if (command === 'download_list') return []
    if (command === 'download_queue') return queued
    return fallback(command, args)
  })
  await signIn()
  await vi.waitFor(() => expect(mount.querySelector('#open-downloads')).not.toBeNull())
  mount.querySelector<HTMLButtonElement>('#open-downloads')!.click()
  const panel = () => mount.querySelector('#downloads-panel')
  const row = () => panel()?.querySelector('#download-queue-list li')
  await vi.waitFor(() => {
    expect(row()?.textContent).toContain('Waiting for Storage')
    expect(row()?.textContent).toContain('Shared Storage')
    expect(row()?.textContent).not.toContain('0.0 MiB')
    expect(panel()?.querySelector('#cancel-active-download')).not.toBeNull()
    expect(panel()?.textContent).toContain('Storage pending')
    expect(panel()?.textContent).not.toContain('Failed — waiting to retry')
    expect(panel()?.querySelector('[aria-label="Retry download"]')).toBeNull()
    expect(panel()?.querySelector('#clear-download-history')).toBeNull()
  })
  const statusCalls = () => vi.mocked(invoke).mock.calls.filter(([command]) => command === 'download_status').length
  const before = statusCalls()
  active = { ...active, phase: 'failed', error: 'DOWNLOAD_WAITING_FOR_SOURCE' }
  queued = [{ ...queued[0]!, error: 'DOWNLOAD_WAITING_FOR_SOURCE' }]
  await vi.waitFor(() => {
    expect(statusCalls()).toBeGreaterThan(before)
    const failed = panel()?.querySelector('#download-queue-list li:nth-child(2)')
    expect(failed?.textContent).toContain('No matching audio source was found.')
    expect(failed?.querySelector('[aria-label="Select audio source"]')).not.toBeNull()
  }, { timeout: 5000 })
  expect(row()?.textContent).toContain('Waiting for Storage')
  expect(row()?.textContent).not.toContain('Storage has not supplied the file yet')
  active = { ...active, phase: 'waiting', error: null }
  queued = [
    { ...queued[0]!, phase: 'queued', error: null, attempt: { kind: 'storage_provider', provider: 'youtube', stage: 'downloading' }, progress_bytes: 2097152 },
    { operation_id: 'active-remote', recording_id: 'active', title: 'Active remote', phase: 'waiting', error: null, attempt: { kind: 'storage_provider', provider: 'flacora', stage: 'searching' } },
  ]
  await vi.waitFor(() => {
    expect(row()?.textContent).toContain('Current attempt: Flacora · Searching for audio')
    const pending = panel()?.querySelector('#download-queue-list li:nth-child(2)')
    expect(pending?.textContent).toContain('Current attempt: YouTube · Downloading audio')
    expect(pending?.textContent).toContain('2.0 MiB')
  }, { timeout: 5000 })
  expect(row()?.textContent).not.toContain('0.0 MiB')
  active = { ...active, phase: 'waiting', error: null, bytes: 1048576, attempt: { kind: 'storage_provider', provider: 'flacora', stage: 'transferring' } }
  await vi.waitFor(() => expect(row()?.textContent).toContain('Current attempt: Flacora · Transferring to Storage'), { timeout: 5000 })
  expect(row()?.textContent).toContain('1.0 MiB')
  active = { ...active, phase: 'waiting', deferred: true, bytes: 0 }
  await vi.waitFor(() => {
    expect(panel()?.querySelector('#cancel-active-download')).toBeNull()
    const durable = [...(panel()?.querySelectorAll('#download-queue-list li') ?? [])].find(item => item.textContent?.includes('Active remote'))
    expect(durable?.textContent).toContain('Current attempt: Flacora · Searching for audio')
    expect(durable?.querySelector('[aria-label="Remove task"]')).not.toBeNull()
  }, { timeout: 5000 })
}, 20_000)
