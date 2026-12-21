import { invoke } from '@tauri-apps/api/core'
import { describe, expect, it, onTestFinished, vi } from 'vitest'
import { nextTick } from 'vue'
import { enter, mount, openCatalogLibrary, openTrackMenu, recording, signIn, submit } from './support/authHarness'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn(), isTauri: () => true }))

const removeTrackOption = () => Array.from(mount.querySelectorAll<HTMLButtonElement>('dialog [role="menuitem"]'))
  .find(button => button.textContent?.trim() === 'Remove from playlist')

async function openRemoveTrack(title: string) {
  await openTrackMenu(title)
  await vi.waitFor(() => expect(removeTrackOption()).toBeDefined())
  return removeTrackOption()!
}

async function removeFromOpenedPlaylist(title: string) {
  const button = await openRemoveTrack(title)
  button.click()
}

describe('offline playlists', () => {
  it('confirms offline playlist deletion and restores the card if sync reports a conflict', async () => {
    const fallback = vi.mocked(invoke).getMockImplementation()!
    const playlist = { id: 'mix', title: 'Desk Mix', revision: 3, item_count: 0 }
    let hidden = false
    let failed = false
    const online = vi.spyOn(window.navigator, 'onLine', 'get').mockReturnValue(false)
    onTestFinished(() => { online.mockRestore() })
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'playlist_page') return { items: hidden ? [] : [playlist], next_cursor: null, cached: true }
      if (command === 'playlist_items') return { playlist, items: [], next_cursor: null, cached: true }
      if (command === 'playlist_delete') {
        if (!failed) {
          failed = true
          throw new Error('SYNC_STORAGE_UNAVAILABLE')
        }
        hidden = true
        return null
      }
      if (command === 'sync_snapshot') {
        hidden = false
        throw Object.assign(new Error('Outbox conflict'), { code: 'OUTBOX_CONFLICT' })
      }
      return fallback(command, args)
    })
    await signIn()
    await vi.waitFor(() => expect(mount.querySelector('#playlist-mix button')).not.toBeNull())
    mount.querySelector<HTMLButtonElement>('#playlist-mix button')!.click()
    await vi.waitFor(() => expect(mount.querySelector('#playlist-options')).not.toBeNull())
    mount.querySelector<HTMLButtonElement>('#playlist-options')!.click()
    await vi.waitFor(() => expect(mount.querySelector('#playlist-delete')).not.toBeNull())
    mount.querySelector<HTMLButtonElement>('#playlist-delete')!.click()
    await nextTick()
    expect(mount.querySelector('#playlist-delete-form')?.textContent).toContain('Desk Mix')
    expect(document.activeElement?.id).toBe('playlist-delete-cancel')
    mount.querySelector<HTMLButtonElement>('#playlist-delete-cancel')!.click()
    await nextTick()
    expect(mount.querySelector('#playlist-delete-form')).toBeNull()
    expect(invoke).not.toHaveBeenCalledWith('playlist_delete', expect.anything())

    mount.querySelector<HTMLButtonElement>('#playlist-delete')!.click()
    await nextTick()
    submit('#playlist-delete-form')
    await vi.waitFor(() => expect(mount.querySelector('main [role="alert"]')?.textContent?.trim()).toBe('Could not delete the playlist.'))
    expect(mount.querySelector('#playlist-mix')).not.toBeNull()
    submit('#playlist-delete-form')
    await vi.waitFor(() => expect(mount.querySelector('#playlist-mix')).toBeNull())
    expect(mount.querySelector('#workspace-heading')?.textContent).not.toContain('Desk Mix')
    expect(invoke).toHaveBeenCalledWith('playlist_delete', {
      playlistId: playlist.id, operationId: expect.any(String), baseVersion: 3,
    })
    const attempts = vi.mocked(invoke).mock.calls.filter(([command]) => command === 'playlist_delete')
    expect(attempts).toHaveLength(2)
    expect(attempts[1]).toEqual(attempts[0])
    expect(invoke).not.toHaveBeenCalledWith('sync_snapshot', expect.anything())
    online.mockReturnValue(true)
    window.dispatchEvent(new Event('online'))
    await vi.waitFor(() => expect(mount.querySelector('#playlist-mix')).not.toBeNull())
  })

  it.each([
    ['#playlist-rename-title', 'Studio Mix', { title: 'Studio Mix' }],
    ['#playlist-description', 'For the studio', { description: 'For the studio' }],
    ['#playlist-description', '', { description: '' }],
  ])('queues a cached playlist edit to %s with %j', async (field, value, patch) => {
    const fallback = vi.mocked(invoke).getMockImplementation()!
    const playlist = { id: 'mix', title: 'Desk Mix', description: 'For the desk', revision: 3, item_count: 0 }
    let updated: typeof playlist & { metadata_status?: 'pending' } = playlist
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'playlist_page') return { items: [updated], next_cursor: null, cached: true }
      if (command === 'playlist_items') return { playlist: updated, items: [], next_cursor: null, cached: true }
      if (command === 'playlist_rename') {
        updated = { ...playlist, ...patch, metadata_status: 'pending' }
        return updated
      }
      return fallback(command, args)
    })
    await signIn()
    await vi.waitFor(() => expect(mount.querySelector('#playlist-mix button')).not.toBeNull())
    mount.querySelector<HTMLButtonElement>('#playlist-mix button')!.click()
    await vi.waitFor(() => expect(mount.querySelector('#playlist-options')).not.toBeNull())
    mount.querySelector<HTMLButtonElement>('#playlist-options')!.click()
    await vi.waitFor(() => expect(mount.querySelector('#playlist-rename')).not.toBeNull())
    mount.querySelector<HTMLButtonElement>('#playlist-rename')!.click()
    await nextTick()
    enter(field, value)
    submit('#playlist-rename-form')
    await vi.waitFor(() => expect(mount.querySelector('#playlist-rename-form')).toBeNull())
    expect(mount.querySelector('#workspace-heading')?.textContent).toContain(updated.title)
    expect(mount.querySelector('#playlist-mix button')?.getAttribute('title')).toBe(updated.title)
    expect(mount.querySelector('#playlist-current-description')?.textContent?.trim() ?? '').toBe(updated.description)
    expect(invoke).toHaveBeenCalledWith('playlist_rename', {
      playlistId: playlist.id, operationId: expect.any(String), baseVersion: 3, ...patch,
    })
  })

  it('queues a removal from a cached playlist and can reload the online list', async () => {
    const fallback = vi.mocked(invoke).getMockImplementation()!
    const playlist = { id: 'cached', title: 'Cached Mix', revision: 1, item_count: 1 }
    let cached = true
    let removed = false
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'playlist_page') return { items: [playlist], next_cursor: null, cached }
      if (command === 'playlist_remove') {
        removed = true
        return { ...playlist, item_count: 0, pending_removals: 1 }
      }
      if (command === 'playlist_items') return {
        playlist: removed ? { ...playlist, item_count: 0, pending_removals: 1 } : playlist,
        cached, next_cursor: null, items: removed ? [] : [
          { id: 'position', recording_id: recording.recording.id, position: 0, recording: recording.recording },
        ],
      }
      return fallback(command, args)
    })
    await signIn()
    await vi.waitFor(() => expect(mount.querySelector('#playlist-cached button')).not.toBeNull())
    expect(mount.querySelector('#library-new-playlist')).toBeNull()
    mount.querySelector<HTMLButtonElement>('#playlist-cached button')!.click()
    await vi.waitFor(() => expect(mount.querySelector('main ol')?.textContent).toContain('Moonlit Signal'))
    expect(mount.querySelector('main [aria-label^="Move"], main [aria-label^="Remove"]')).toBeNull()
    await removeFromOpenedPlaylist('Moonlit Signal')
    await vi.waitFor(() => expect(mount.textContent).toContain('Changes are saved on this device'))
    expect(mount.querySelector('main ol')).toBeNull()
    expect(invoke).toHaveBeenCalledWith('playlist_remove', expect.objectContaining({ cached: true, baseVersion: 1 }))
    cached = false
    mount.querySelector<HTMLButtonElement>('#open-library')!.click()
    await vi.waitFor(() => expect(mount.querySelector('#library-playlists-card button')).not.toBeNull())
    mount.querySelector<HTMLButtonElement>('#library-playlists-card button')!.click()
    mount.querySelector<HTMLButtonElement>('#toggle-media-library')!.click()
    await nextTick()
    await vi.waitFor(() => expect(mount.querySelector('#library-reload-playlists')).not.toBeNull())
    mount.querySelector<HTMLButtonElement>('#library-reload-playlists')!.click()
    await vi.waitFor(() => expect(mount.querySelector('#library-reload-playlists')).toBeNull())
  })

  it('adds a catalog track and retries its removal from the playlist', async () => {
    const fallback = vi.mocked(invoke).getMockImplementation()!
    const playlist = { id: 'existing', title: 'Desk Mix', revision: 1, item_count: 0 }
    const updated = { ...playlist, revision: 2, item_count: 1 }
    let removed = false
    let removals = 0
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'catalog_page') return { items: [recording], next_cursor: null }
      if (command === 'playlist_page') return { items: [playlist], next_cursor: null }
      if (command === 'playlist_insert') return updated
      if (command === 'playlist_remove') {
        if (++removals === 1) throw new Error('Simulated network failure')
        removed = true
        return { ...updated, revision: 3, item_count: 0 }
      }
      if (command === 'playlist_items' && removed) return { playlist: { ...updated, revision: 3, item_count: 0 }, next_cursor: null, items: [] }
      if (command === 'playlist_items') return { playlist: updated, next_cursor: null, items: [
        { id: 'position', recording_id: recording.recording.id, position: 0, recording: recording.recording },
      ] }
      return fallback(command, args)
    })
    await signIn()
    await openCatalogLibrary()
    await openTrackMenu('Moonlit Signal')
    expect(removeTrackOption()).toBeUndefined()
    const add = '[aria-label="Add Moonlit Signal to playlist"]'
    await vi.waitFor(() => expect(mount.querySelector(add)).not.toBeNull())
    mount.querySelector<HTMLButtonElement>(add)!.click()
    await vi.waitFor(() => expect(mount.querySelector('dialog #playlist-add-track')).not.toBeNull())
    const picker = mount.querySelector('#playlist-add-track')!
    expect(picker.querySelector('select')).toBeNull()
    expect(picker.querySelector<HTMLButtonElement>('button[type="submit"]')?.disabled).toBe(true)
    const card = picker.querySelector<HTMLButtonElement>('button[aria-pressed="false"]')!
    expect(card.textContent).toContain('Desk Mix')
    card.click()
    await vi.waitFor(() => expect(card.getAttribute('aria-pressed')).toBe('true'))
    submit('#playlist-add-track')
    await vi.waitFor(() => expect(mount.querySelector('main h1')?.textContent?.trim()).toBe('Desk Mix'))
    await vi.waitFor(() => expect(mount.querySelector('main ol')?.textContent).toContain('Moonlit Signal'))
    expect(invoke).toHaveBeenCalledWith('playlist_insert', expect.objectContaining({
      playlistId: playlist.id, input: expect.objectContaining({ action: 'insert', base_version: 1, recording_id: recording.recording.id }),
    }))
    await removeFromOpenedPlaylist('Moonlit Signal')
    await vi.waitFor(() => expect(mount.querySelector('main [role=alert]')).not.toBeNull())
    await removeFromOpenedPlaylist('Moonlit Signal')
    await vi.waitFor(() => expect(mount.querySelector('main ol')).toBeNull())
    const calls = vi.mocked(invoke).mock.calls.filter(([name]) => name === 'playlist_remove')
    expect(calls).toHaveLength(2)
    expect(calls[0]).toEqual(calls[1])
  })

  it('queues an addition from the cached catalog and shows the locally saved position', async () => {
    const fallback = vi.mocked(invoke).getMockImplementation()!
    const playlist = { id: 'existing', title: 'Desk Mix', revision: 1, item_count: 0 }
    const updated = { ...playlist, item_count: 1, pending_insertions: 1 }
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'catalog_page') return { items: [recording], next_cursor: null, cached: true }
      if (command === 'playlist_page') return { items: [playlist], next_cursor: null, cached: true }
      if (command === 'playlist_insert') return updated
      if (command === 'playlist_items') return { playlist: updated, next_cursor: null, cached: true, items: [
        { id: 'position', recording_id: recording.recording.id, position: 0, recording: recording.recording, pending_insertion: true },
      ] }
      return fallback(command, args)
    })
    await signIn()
    await openCatalogLibrary()
    await openTrackMenu('Moonlit Signal')
    const add = '[aria-label="Add Moonlit Signal to playlist"]'
    await vi.waitFor(() => expect(mount.querySelector(add)).not.toBeNull())
    mount.querySelector<HTMLButtonElement>(add)!.click()
    await vi.waitFor(() => expect(mount.querySelector('dialog #playlist-add-track')).not.toBeNull())
    const picker = mount.querySelector('#playlist-add-track')!
    expect(picker.querySelector('select')).toBeNull()
    expect(picker.querySelector<HTMLButtonElement>('button[type="submit"]')?.disabled).toBe(true)
    const card = picker.querySelector<HTMLButtonElement>('button[aria-pressed="false"]')!
    expect(card.textContent).toContain('Desk Mix')
    card.click()
    await vi.waitFor(() => expect(card.getAttribute('aria-pressed')).toBe('true'))
    submit('#playlist-add-track')
    await vi.waitFor(() => expect(mount.querySelector('main ol')?.textContent).toContain('Moonlit Signal'))
    expect(invoke).toHaveBeenCalledWith('playlist_insert', expect.objectContaining({ playlistId: playlist.id, cached: true }))
    expect(mount.querySelector('main')?.textContent).toContain('Changes are saved on this device and waiting to sync.')
    expect((await openRemoveTrack('Moonlit Signal')).disabled).toBe(true)
  })

  it('shows a previously saved offline order without exposing move controls', async () => {
    const fallback = vi.mocked(invoke).getMockImplementation()!
    const playlist = { id: 'existing', title: 'Desk Mix', revision: 1, item_count: 2 }
    const order = ['second', 'first']
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'playlist_page') return { items: [playlist], next_cursor: null, cached: true }
      if (command === 'playlist_items') return { playlist, next_cursor: null, cached: true, pending_moves: true, items: order.map((id, position) => ({
        id, position, recording_id: id, recording: { ...recording.recording, id, title: id },
      })) }
      return fallback(command, args)
    })
    await signIn()
    await vi.waitFor(() => expect(mount.querySelector('#playlist-existing button')).not.toBeNull())
    mount.querySelector<HTMLButtonElement>('#playlist-existing button')!.click()
    await vi.waitFor(() => expect(mount.querySelectorAll('main ol li')).toHaveLength(2))
    expect(mount.querySelector('main ol li')?.textContent).toContain('second')
    expect(mount.querySelector('main [aria-label^="Move"]')).toBeNull()
    await openRemoveTrack('second')
    expect(mount.querySelector('dialog [aria-label^="Move"]')).toBeNull()
    expect(invoke).not.toHaveBeenCalledWith('playlist_move', expect.anything())
    expect(mount.querySelector('main')?.textContent).toContain('Changes are saved on this device and waiting to sync.')
  })

  it('removes a playlist position after refreshing a conflicting revision', async () => {
    const fallback = vi.mocked(invoke).getMockImplementation()!
    const playlist = { id: 'existing', title: 'Desk Mix', revision: 1, item_count: 2 }
    let removed = false
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'playlist_page') return { items: [playlist], next_cursor: null }
      if (command === 'playlist_items') {
        const { cursor } = args as { cursor: string | null }
        const position = cursor ? 1 : 0
        const id = removed || cursor ? 'second' : 'first'
        return {
          playlist: { ...playlist },
          next_cursor: removed || cursor ? null : 'next',
          items: [{
            id, position, recording_id: recording.recording.id,
            recording: { ...recording.recording, title: id },
          }],
        }
      }
      if (command === 'playlist_remove') {
        // eslint-disable-next-line prefer-promise-reject-errors -- Tauri rejects with the serialized error code.
        if (++playlist.revision === 2) return Promise.reject('SYNC_CONFLICT')
        removed = true
        playlist.item_count = 1
        return { ...playlist }
      }
      return fallback(command, args)
    })
    await signIn()
    await vi.waitFor(() => expect(mount.querySelector('#playlist-existing button')).not.toBeNull())
    mount.querySelector<HTMLButtonElement>('#playlist-existing button')!.click()
    await vi.waitFor(() => expect(mount.querySelectorAll('main ol li')).toHaveLength(2))
    expect(mount.querySelector('#playlist-items-more')).toBeNull()
    await removeFromOpenedPlaylist('first')
    await vi.waitFor(() => expect(mount.querySelector('main [role=alert]')).not.toBeNull())
    await vi.waitFor(() => expect(mount.querySelectorAll('main ol li')).toHaveLength(2))
    await removeFromOpenedPlaylist('first')
    await vi.waitFor(() => expect(mount.querySelectorAll('main ol li')).toHaveLength(1))
    expect(mount.querySelector('main ol li')?.textContent).toContain('second')
    const calls = vi.mocked(invoke).mock.calls.filter(([name]) => name === 'playlist_remove')
    expect(calls.map(([, args]) => args)).toEqual([
      { playlistId: playlist.id, itemId: 'first', baseVersion: 1, operationId: expect.any(String) },
      { playlistId: playlist.id, itemId: 'first', baseVersion: 2, operationId: expect.any(String) },
    ])
    expect(calls[0]?.[1]).not.toMatchObject({ operationId: (calls[1]?.[1] as { operationId: string }).operationId })
  })

  it('lists private playlists and keeps the original operation when a create is retried', async () => {
    const defaultInvoke = vi.mocked(invoke).getMockImplementation()!
    const initial = { id: 'existing', title: 'Desk Mix', revision: 1, item_count: 2 }
    let attempts = 0
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'playlist_page') return { items: [initial], next_cursor: null }
      if (command === 'playlist_create') {
        if (++attempts === 1) throw new Error('Simulated network failure')
        const { input } = args as { input: { id: string; title: string } }
        return { ...input, revision: 1, item_count: 0 }
      }
      return defaultInvoke(command, args)
    })
    await signIn()
    mount.querySelector<HTMLButtonElement>('#toggle-media-library')!.click()
    await nextTick()
    await vi.waitFor(() => expect(mount.querySelector('#playlist-existing')?.textContent).toContain('Desk Mix'))
    mount.querySelector<HTMLButtonElement>('#open-library')!.click()
    await vi.waitFor(() => expect(mount.querySelector('#library-playlists-card button')).not.toBeNull())
    mount.querySelector<HTMLButtonElement>('#library-playlists-card button')!.click()
    await vi.waitFor(() => expect(mount.querySelector('#library-new-playlist')).not.toBeNull())
    mount.querySelector<HTMLButtonElement>('#library-new-playlist button')!.click()
    await nextTick()
    enter('#playlist-title', 'New Mix')
    submit('#library-create-playlist')
    await vi.waitFor(() => expect(mount.querySelector('#library-create-playlist [role=alert]')).not.toBeNull())
    submit('#library-create-playlist')
    await vi.waitFor(() => expect(mount.querySelector('#library-create-playlist')).toBeNull())
    const calls = vi.mocked(invoke).mock.calls.filter(([name]) => name === 'playlist_create')
    expect(calls).toHaveLength(2)
    expect(calls[0]).toEqual(calls[1])
    expect(mount.querySelector('#media-library ul')?.firstElementChild?.textContent).toContain('New Mix')
    mount.querySelector<HTMLButtonElement>('#toggle-media-library')!.click()
    await nextTick()
    expect(mount.querySelector('#media-library [aria-label="New Mix"]')).not.toBeNull()
  })

  it('creates a playlist from the offline library and shows it as pending', async () => {
    let online = false
    const connectivity = vi.spyOn(navigator, 'onLine', 'get').mockImplementation(() => online)
    onTestFinished(() => connectivity.mockRestore())
    const fallback = vi.mocked(invoke).getMockImplementation()!
    let draft: { id: string; title: string; revision: number; item_count: number } | undefined
    let synced = false
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'playlist_page') return { items: synced && draft ? [draft] : [], next_cursor: null, cached: !synced }
      if (command === 'playlist_create') {
        const { input } = args as { input: { id: string; title: string } }
        draft = { ...input, revision: 1, item_count: 0 }
        return { ...draft, creation_status: 'pending' }
      }
      if (command === 'sync_snapshot') { synced = true; return null }
      return fallback(command, args)
    })
    await signIn()
    mount.querySelector<HTMLButtonElement>('#toggle-media-library')!.click()
    await nextTick()
    mount.querySelector<HTMLButtonElement>('#open-library')!.click()
    await vi.waitFor(() => expect(mount.querySelector('#library-playlists-card button')).not.toBeNull())
    mount.querySelector<HTMLButtonElement>('#library-playlists-card button')!.click()
    await vi.waitFor(() => expect(mount.querySelector('#library-reload-playlists')).not.toBeNull())
    mount.querySelector<HTMLButtonElement>('#library-new-playlist button')!.click()
    await nextTick()
    enter('#playlist-title', 'Offline Mix')
    submit('#library-create-playlist')
    await vi.waitFor(() => expect(mount.querySelector('#media-library ul')?.textContent).toContain('Offline Mix'))
    expect(invoke).toHaveBeenCalledWith('playlist_create', {
      input: { id: expect.any(String), title: 'Offline Mix' }, operationId: expect.any(String), cached: true,
    })
    expect(mount.querySelector('#media-library ul')?.textContent).toContain('Pending sync')
    online = true
    window.dispatchEvent(new Event('online'))
    await vi.waitFor(() => {
      expect(mount.querySelector('#media-library ul')?.textContent).toContain('Offline Mix')
      expect(mount.querySelector('#media-library ul')?.textContent).not.toContain('Pending sync')
    })
  })
})
