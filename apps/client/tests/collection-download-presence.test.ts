import { invoke } from '@tauri-apps/api/core'
import { expect, it, vi } from 'vitest'
import { enter, mount, recording, signIn, submit } from './support/authHarness'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn(), isTauri: () => true }))

const first = recording.recording
const second = { ...first, id: '24056e49-0a2a-46a8-9302-6af96144cc3f', title: 'Second track' }
const tracks = [first, second]
const file = (track: typeof first) => ({
  recording_id: track.id, asset_id: `asset-${track.id}`, title: track.title, size_bytes: 4096, duration_ms: 90000,
})

it.each(['album', 'playlist'] as const)('shows verified %s files while the full scan is blocked and updates a completed transfer', async (route) => {
  const fallback = vi.mocked(invoke).getMockImplementation()!
  const playlist = { id: 'archive', title: 'Archive', revision: 1, item_count: 2 }
  const held = new Promise(() => {})
  let secondReady = false
  let firstPresent = true
  const priorityCalls: string[][] = []
  vi.mocked(invoke).mockImplementation(async (command, args) => {
    if (command === 'download_inventory_snapshot') {
      const request = args as { recordingIds?: string[]; reconcile?: boolean; preview?: boolean }
      if (request.recordingIds) {
        priorityCalls.push(request.recordingIds)
        const present = [...(firstPresent ? [first] : []), ...(secondReady ? [second] : [])]
        return { revision: 'fixture', items: present.filter(track => request.recordingIds!.includes(track.id)).map(file) }
      }
      if (request.reconcile) return held
      // Registry claims both files, even before the fixture's physical checks succeed.
      return { revision: 'fixture', items: tracks.map(file) }
    }
    if (command === 'download_status') return secondReady
      ? { recording_id: second.id, phase: 'ready', bytes: 4096, error: null }
      : { recording_id: second.id, phase: 'downloading', bytes: 1024, error: null }
    if (command === 'playlist_page') return { items: [playlist], next_cursor: null }
    if (command === 'playlist_items') return {
      playlist,
      items: tracks.map((track, position) => ({ id: String(position), recording_id: track.id, position, recording: track })),
      next_cursor: null,
    }
    if (command === 'catalog_page') {
      const { view } = args as { view: { kind: string; filter?: string } }
      if (view.kind === 'release') return {
        items: tracks.map(track => ({ kind: 'recording', recording: track })), next_cursor: null,
      }
      if (view.filter === 'release') return {
        items: [{ kind: 'release', release: { id: 'release-1', title: 'Moon Album', artists: first.artists } }],
        next_cursor: null,
      }
    }
    return fallback(command, args)
  })
  await signIn()
  if (route === 'album') {
    enter('#catalog-query', 'moon')
    submit('#catalog-search')
    await vi.waitFor(() => expect(mount.querySelector('[data-catalog-filter=release]')).not.toBeNull())
    mount.querySelector<HTMLButtonElement>('[data-catalog-filter=release]')!.click()
  }
  const selector = route === 'album' ? 'main button:has([title="Moon Album"])' : '#playlist-archive button'
  await vi.waitFor(() => expect(mount.querySelector(selector)).not.toBeNull())
  const sourceSearches = () => vi.mocked(invoke).mock.calls.filter(([command]) => command === 'search_music').length
  const beforeCollection = sourceSearches()
  mount.querySelector<HTMLButtonElement>(selector)!.click()
  const saved = (title: string) => mount.querySelector(`main button[data-track-download-row][aria-label="${title} downloaded"]`)
  await vi.waitFor(() => expect(saved(first.title)).not.toBeNull())
  expect(saved(first.title)?.getAttribute('title')).toBe('')
  expect(saved(second.title)).toBeNull()
  expect(priorityCalls).toEqual([[first.id, second.id]])
  expect(invoke).toHaveBeenCalledWith('download_inventory_snapshot', { knownRevision: 'fixture', reconcile: true })

  // In the next job poll: the second file is committed; the first disappeared.
  secondReady = true
  firstPresent = false
  await vi.waitFor(() => {
    expect(saved(second.title)).not.toBeNull()
    expect(saved(first.title)).toBeNull()
  }, { timeout: 3000 })
  expect(priorityCalls).toEqual([[first.id, second.id], [first.id, second.id]])
  expect(sourceSearches()).toBe(beforeCollection)
})
