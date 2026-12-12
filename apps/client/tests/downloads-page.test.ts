import { invoke } from '@tauri-apps/api/core'
import { expect, it, vi } from 'vitest'
import { mount, signIn } from './support/authHarness'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn(), isTauri: () => true }))

it('shows actionable download errors beside the affected track and the timestamp on saved files', async () => {
  const fallback = vi.mocked(invoke).getMockImplementation()!
  const artwork = 'https://cdn-images.dzcdn.net/images/cover/abc/250x250.jpg'
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === 'download_list') return [{
      recording_id: 'saved', title: 'Saved track', artist: 'Example artist', album: 'Example album',
      size_bytes: 1048576, duration_ms: 90000, saved_at: 1700000000,
    }]
    if (command === 'download_queue') return [{
      operation_id: 'needs-retry', recording_id: 'failed', title: 'Failed track', artist: 'Example artist',
      album: 'Example album', artwork_key: artwork, source_key: 'external:youtube:abcdefghijk',
      phase: 'retry', error: 'DOWNLOAD_IDENTITY_MISMATCH',
    }]
    if (command === 'discovery_artwork') return 'data:image/jpeg;base64,/9j/'
    return fallback(command, args)
  })
  await signIn()
  await vi.waitFor(() => expect(mount.querySelector('#open-downloads')).not.toBeNull())
  mount.querySelector<HTMLButtonElement>('#open-downloads')!.click()
  const panel = () => mount.querySelector('#downloads-panel')
  const row = () => [...(panel()?.querySelectorAll('li') ?? [])].find(item => item.textContent?.includes('Failed track'))
  await vi.waitFor(() => {
    expect(row()?.textContent).toContain('Example artist')
    expect(row()?.textContent).toContain('Example album')
    expect(row()?.textContent).toContain('YouTube')
    expect(row()?.textContent).toContain('Audio duration does not match the recording metadata.')
    expect(row()?.querySelector('img')).not.toBeNull()
    expect(panel()?.querySelector('time')?.dateTime).toBe('2023-11-14T22:13:20.000Z')
  })
  row()?.querySelector<HTMLButtonElement>('[aria-label="Retry download"]')?.click()
  await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith('download_retry', { operationId: 'needs-retry' }))
})
