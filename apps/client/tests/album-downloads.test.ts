import { invoke } from '@tauri-apps/api/core'
import { expect, it, vi } from 'vitest'
import { enter, mount, recording, signIn, submit } from './support/authHarness'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn(), isTauri: () => true }))

it('counts local files when the catalog album has another page without claiming the album is complete', async () => {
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
  const badge = () => mount.querySelector('[data-album-download-status]')?.textContent?.trim()
  await vi.waitFor(() => expect(badge()).toBe('Downloaded: 1'))
  mount.querySelector<HTMLButtonElement>('#catalog-more')!.click()
  await vi.waitFor(() => expect(badge()).toBe('Downloaded 1/2'))
})

it('keeps fetching and queuing catalog album pages after navigating to Downloads', async () => {
  const second = { ...recording, recording: { ...recording.recording, id: 'later-recording', title: 'Later track' } }
  const fallback = vi.mocked(invoke).getMockImplementation()!
  let releasePage!: () => void
  let finishTransfer!: () => void
  const laterPage = new Promise((resolve) => {
    releasePage = () => resolve({ items: [recording, second], next_cursor: null })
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
  await vi.waitFor(() => expect(download()?.disabled).toBe(false))
  download()!.click()
  try {
    mount.querySelector<HTMLButtonElement>('#open-downloads')!.click()
    const panel = () => mount.querySelector('#downloads-panel')?.textContent
    await vi.waitFor(() => expect(panel()).toContain(recording.recording.title))
    releasePage()
    await vi.waitFor(() => expect(panel()).toContain(second.recording.title))
    expect(invoke).not.toHaveBeenCalledWith('download_start', { recordingId: second.recording.id })
  } finally {
    releasePage()
    finishTransfer()
  }
  await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith('download_start', { recordingId: second.recording.id }))
  expect(vi.mocked(invoke).mock.calls.filter(([command]) => command === 'download_start')).toHaveLength(2)
})
