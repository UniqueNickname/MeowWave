import { invoke } from '@tauri-apps/api/core'
import { expect, it, vi } from 'vitest'
import { enter, mount, recording, signIn, submit } from './support/authHarness'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn(), isTauri: () => true }))

it('automatically loads every album page and reports the complete track count', async () => {
  const fallback = vi.mocked(invoke).getMockImplementation()!
  const local = { recording_id: recording.recording.id, title: recording.recording.title, duration_ms: 90000, size_bytes: 4096 }
  const second = { ...recording, recording: { ...recording.recording, id: 'later-recording', title: 'Later track' } }
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === 'download_list') return [local]
    if (command === 'catalog_page') {
      const { view, cursor } = args as { view: { kind: string; filter?: string }; cursor: string | null }
      if (view.kind === 'release') {
        return cursor ? { items: [second], next_cursor: null } : { items: [recording], next_cursor: 'later-page' }
      }
      if (view.filter === 'release') {
        return { items: [{ kind: 'release', release: { id: 'release-1', title: 'Moon Album', artists: recording.recording.artists } }], next_cursor: null }
      }
    }
    return fallback(command, args)
  })
  await signIn()
  enter('#catalog-query', 'moon')
  submit('#catalog-search')
  await vi.waitFor(() => expect(mount.querySelector('[data-catalog-filter=release]')).not.toBeNull())
  mount.querySelector<HTMLButtonElement>('[data-catalog-filter=release]')!.click()
  const album = () => mount.querySelector<HTMLButtonElement>('main button:has([title="Moon Album"])')
  await vi.waitFor(() => expect(album()).not.toBeNull())
  album()!.click()
  const actions = () => mount.querySelector('[data-collection-actions]')
  await vi.waitFor(() => expect(actions()?.querySelector('[aria-label="Download Moon Album"]')?.getAttribute('title')).toBe('Downloaded 1/2'))
  expect(actions()?.textContent).not.toContain('Downloaded 1/2')
  expect(actions()?.querySelector('[role="status"]')).toBeNull()
  expect(mount.querySelector('main')?.textContent).toContain(second.recording.title)
  expect(mount.querySelector('#catalog-more')).toBeNull()
})

it('loads the complete album before downloading and keeps its queue across navigation', async () => {
  const second = { ...recording, recording: { ...recording.recording, id: 'later-recording', title: 'Later track' } }
  const fallback = vi.mocked(invoke).getMockImplementation()!
  let releasePage!: () => void
  let finishTransfer!: () => void
  const laterPage = new Promise((resolve) => {
    releasePage = () => resolve({ items: [second], next_cursor: null })
  })
  const transfer = new Promise<void>((resolve) => { finishTransfer = resolve })
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === 'download_list' || command === 'download_queue') return []
    if (command === 'download_start') {
      if ((args as { recordingId: string }).recordingId === recording.recording.id) return transfer
      return null
    }
    if (command === 'catalog_page') {
      const { view, cursor } = args as { view: { kind: string; filter?: string }; cursor: string | null }
      if (view.kind === 'release') return cursor ? laterPage : { items: [recording], next_cursor: 'later-page' }
      if (view.filter === 'release') {
        return { items: [{ kind: 'release', release: { id: 'release-1', title: 'Moon Album', artists: recording.recording.artists } }], next_cursor: null }
      }
    }
    return fallback(command, args)
  })
  await signIn()
  enter('#catalog-query', 'moon')
  submit('#catalog-search')
  await vi.waitFor(() => expect(mount.querySelector('[data-catalog-filter=release]')).not.toBeNull())
  mount.querySelector<HTMLButtonElement>('[data-catalog-filter=release]')!.click()
  const album = () => mount.querySelector<HTMLButtonElement>('main button:has([title="Moon Album"])')
  await vi.waitFor(() => expect(album()).not.toBeNull())
  album()!.click()
  const download = () => mount.querySelector<HTMLButtonElement>('[aria-label="Download Moon Album"]')
  await vi.waitFor(() => expect(vi.mocked(invoke).mock.calls.some(([command, args]) => command === 'catalog_page' && (args as { cursor?: string })?.cursor === 'later-page')).toBe(true))
  expect(download()).toBeNull()
  releasePage()
  await vi.waitFor(() => expect(download()?.disabled).toBe(false))
  download()!.click()
  try {
    mount.querySelector<HTMLButtonElement>('#open-downloads')!.click()
    const panel = () => mount.querySelector('#downloads-panel')?.textContent
    await vi.waitFor(() => expect(panel()).toContain(recording.recording.title))
    await vi.waitFor(() => expect(panel()).toContain(second.recording.title))
    expect(invoke).not.toHaveBeenCalledWith('download_start', { recordingId: second.recording.id })
  } finally {
    releasePage()
    finishTransfer()
  }
  await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith('download_start', { recordingId: second.recording.id }))
  expect(vi.mocked(invoke).mock.calls.filter(([command]) => command === 'download_start')).toHaveLength(2)
})

it('saves an album opened from Downloads with its cached release group', async () => {
  const defaultInvoke = vi.mocked(invoke).getMockImplementation()!
  const album = { id: 'release-id', group_id: 'group-id', title: 'Cached Album', type: 'album', artists: [] }
  const track = { ...recording.recording, metadata: { album_title: album.title, release_id: album.id, discovery_album_id: '12345' } }
  const idle = { active: false, pending: false, conflict: false }
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === 'download_list') return [{ recording_id: track.id, title: track.title, size_bytes: 4096, duration_ms: track.duration_ms, album: album.title, artwork_key: album.id }]
    if (command === 'catalog_metadata') return { [track.id]: track }
    if (command === 'player_recording') return track
    if (command === 'catalog_page' && (args as { view: { kind: string } }).view.kind === 'release') {
      return { items: [{ kind: 'recording', recording: track }], next_cursor: null, cached: true, release: album }
    }
    if (command === 'saved_album_state') return idle
    if (command === 'set_saved_album') return { ...idle, active: true }
    return defaultInvoke(command, args)
  })
  await signIn()
  mount.querySelector<HTMLButtonElement>('#open-downloads')!.click()
  const menu = `[aria-label="More actions for ${track.title}"]`
  await vi.waitFor(() => expect(mount.querySelector(menu)).not.toBeNull())
  mount.querySelector<HTMLButtonElement>(menu)!.click()
  await vi.waitFor(() => expect(mount.querySelector('[role="menu"]')).not.toBeNull())
  const albumAction = [...mount.querySelectorAll<HTMLButtonElement>('[role="menuitem"]')].find(button => button.textContent?.includes('Go to album'))
  albumAction!.click()
  await vi.waitFor(() => expect(mount.querySelector('#workspace-heading')?.textContent).toBe(album.title))
  await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith('saved_album_state', { groupId: album.group_id }))
  mount.querySelector<HTMLButtonElement>('#album-like')!.click()
  await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith('set_saved_album', {
    groupId: album.group_id, active: true, operationId: expect.any(String),
  }))
})
