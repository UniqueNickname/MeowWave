import { invoke } from '@tauri-apps/api/core'
import { expect, it, vi } from 'vitest'
import { mount, recording, signIn } from './support/authHarness'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn(), isTauri: () => true }))

it('enables durable playlist downloads only on request and manages the intention', async () => {
  const fallback = vi.mocked(invoke).getMockImplementation()!
  const playlist = { id: 'existing', title: 'Desk Mix', revision: 1, item_count: 3 }
  const first = recording.recording
  const second = { ...first, id: 'second-recording', title: 'Second track' }
  const item = (id: string, track: typeof first, position: number) => ({ id, recording_id: track.id, position, recording: track })
  let enabled = false
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === 'download_list') return [{ recording_id: first.id, title: first.title, size_bytes: 4096 }]
    if (command === 'download_queue') return []
    if (command === 'playlist_page') return { items: [playlist], next_cursor: null }
    if (command === 'playlist_items') {
      const cursor = (args as { cursor: string | null }).cursor
      return { playlist, items: cursor ? [item('b', second, 1), item('c', second, 2)] : [item('a', first, 0)], next_cursor: cursor ? null : 'next' }
    }
    if (command === 'playlist_download_enabled') return enabled
    if (command === 'set_playlist_download_enabled') {
      enabled = (args as { enabled: boolean }).enabled
      return enabled
    }
    return fallback(command, args)
  })
  await signIn()
  await vi.waitFor(() => expect(mount.querySelector('#playlist-existing button')).not.toBeNull())
  mount.querySelector<HTMLButtonElement>('#playlist-existing button')!.click()
  const download = () => mount.querySelector<HTMLButtonElement>('main [aria-label="Download Desk Mix"]')
  await vi.waitFor(() => expect(download()?.disabled).toBe(false))
  await vi.waitFor(() => expect(download()?.title).toContain('Downloaded 1/2'))
  expect(download()?.closest('[data-collection-actions]')?.textContent).not.toContain('Downloaded 1/2')
  expect(invoke).not.toHaveBeenCalledWith('download_start', expect.anything())
  download()!.click()
  await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith('set_playlist_download_enabled', { playlistId: playlist.id, enabled: true }))
  await vi.waitFor(() => expect(download()?.getAttribute('aria-pressed')).toBe('true'))
  expect(download()?.title).toContain('Automatic download enabled')
  expect(download()?.closest('[data-collection-actions]')?.querySelector('[role="status"]')).toBeNull()
  download()!.click()
  await vi.waitFor(() => expect(mount.querySelector('dialog[open]')).not.toBeNull())
  const disable = Array.from(mount.querySelectorAll<HTMLButtonElement>('dialog button')).find(button => button.textContent?.trim() === 'Disable downloads')
  expect(disable).toBeDefined()
  disable!.click()
  await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith('set_playlist_download_enabled', { playlistId: playlist.id, enabled: false }))
  expect(invoke).not.toHaveBeenCalledWith('download_start', expect.anything())
})
