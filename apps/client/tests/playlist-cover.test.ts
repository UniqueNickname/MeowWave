import { invoke } from '@tauri-apps/api/core'
import { expect, it, vi } from 'vitest'
import { mount, recording, signIn } from './support/authHarness'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn(), isTauri: () => true }))

it('selects an existing track cover and never opens a file upload', async () => {
  const fallback = vi.mocked(invoke).getMockImplementation()!
  const playlist = { id: 'existing', title: 'Desk Mix', revision: 1, item_count: 1, cover: undefined as string | undefined }
  const cover = 'data:image/webp;base64,fixture'
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === 'playlist_page') return { items: [playlist], next_cursor: null }
    if (command === 'playlist_items') return { playlist, items: [{ id: 'entry', position: 0, recording_id: recording.recording.id, recording: recording.recording }], next_cursor: null }
    if (command === 'playlist_rename') {
      playlist.cover = recording.recording.id
      return { ...playlist }
    }
    if (command === 'catalog_artwork') return cover
    return fallback(command, args)
  })
  await signIn()
  await vi.waitFor(() => expect(mount.querySelector('#playlist-existing button')).not.toBeNull())
  mount.querySelector<HTMLButtonElement>('#playlist-existing button')!.click()
  await vi.waitFor(() => expect(mount.querySelector('#playlist-options')).not.toBeNull())
  mount.querySelector<HTMLButtonElement>('#playlist-options')!.click()
  await vi.waitFor(() => expect(mount.querySelector('#playlist-cover')).not.toBeNull())
  expect(mount.querySelector('dialog input[type="file"]')).toBeNull()
  mount.querySelector<HTMLButtonElement>('#playlist-cover')!.click()
  const choice = () => mount.querySelector<HTMLButtonElement>('dialog button:has([title="Moonlit Signal"])')
  await vi.waitFor(() => expect(choice()).not.toBeNull())
  choice()!.click()
  await vi.waitFor(() => expect(mount.querySelector('dialog')).toBeNull())
  expect(invoke).toHaveBeenCalledWith('playlist_rename', expect.objectContaining({ playlistId: playlist.id, cover: recording.recording.id, baseVersion: 1 }))
  expect(mount.querySelector('#playlist-existing img')?.getAttribute('src')).toBe(cover)
  mount.querySelector<HTMLButtonElement>('[aria-label="Home"]')!.click()
  await vi.waitFor(() => expect(mount.querySelector('main button:has([title="Desk Mix"]) img')?.getAttribute('src')).toBe(cover))
})
