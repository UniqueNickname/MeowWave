import { invoke } from '@tauri-apps/api/core'
import { describe, expect, it, vi } from 'vitest'
import { mount, recording, signIn } from './support/authHarness'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn(), isTauri: () => true }))

describe('playlist conflict resolution', () => {
  it('retries a description edit at the displayed revision and discards a rename without a server copy', async () => {
    const fallback = vi.mocked(invoke).getMockImplementation()!
    let conflicts = [
      { op_id: 'edit', title: null, server_title: 'Server mix', description: '', server_description: 'Server notes', current_revision: 5, can_retry: true },
      { op_id: 'deleted', title: 'Removed mix', server_title: null, description: null, server_description: null, current_revision: null, can_retry: false },
    ]
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'playlist_rename_conflicts') return conflicts
      if (command === 'resolve_playlist_rename') {
        const { operationId } = args as { operationId: string }
        conflicts = conflicts.filter(({ op_id }) => op_id !== operationId)
        return null
      }
      return fallback(command, args)
    })
    await signIn()
    mount.querySelector<HTMLButtonElement>('#open-account')!.click()
    const review = '[aria-labelledby="playlist-rename-conflicts-heading"]'
    await vi.waitFor(() => expect(mount.querySelector(review)?.textContent).toContain('Server copy: Server mix'))
    expect(mount.querySelector(review)?.textContent).toContain('Your description: No description')
    expect(mount.querySelector(review)?.textContent).toContain('Server description: Server notes')
    expect(mount.querySelector(review)?.textContent).toContain('Current playlist revision 5')
    expect(mount.querySelectorAll(`${review} [data-action="retry"]`)).toHaveLength(1)
    mount.querySelector<HTMLButtonElement>(`${review} li:last-child [data-action="discard"]`)!.click()
    await vi.waitFor(() => expect(mount.querySelector(review)?.textContent).not.toContain('Removed mix'))
    expect(invoke).toHaveBeenCalledWith('resolve_playlist_rename', { operationId: 'deleted', action: 'discard', revision: null })
    mount.querySelector<HTMLButtonElement>(`${review} [data-action="retry"]`)!.click()
    await vi.waitFor(() => expect(mount.querySelector(review)).toBeNull())
    expect(invoke).toHaveBeenCalledWith('resolve_playlist_rename', { operationId: 'edit', action: 'retry', revision: 5 })
    expect(invoke).toHaveBeenCalledWith('sync_snapshot', expect.anything())
  })

  it('discards or retries conflicted playlist drafts from the account screen', async () => {
    const fallback = vi.mocked(invoke).getMockImplementation()!
    let conflicts = [
      { op_id: 'discard', title: 'Discard this mix', server_title: 'Server mix' },
      { op_id: 'retry', title: 'Keep this mix', server_title: null },
    ]
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'playlist_creation_conflicts') return conflicts
      if (command === 'playlist_page') return {
        items: conflicts.map(({ op_id, title }) => ({ id: op_id, title, revision: 1, item_count: 0, creation_status: 'conflict' })),
        next_cursor: null, cached: true,
      }
      if (command === 'resolve_playlist_creation') {
        const { operationId } = args as { operationId: string }
        conflicts = conflicts.filter(({ op_id }) => op_id !== operationId)
        return null
      }
      return fallback(command, args)
    })
    await signIn()
    await vi.waitFor(() => expect(mount.querySelector('#playlist-discard')).not.toBeNull())
    mount.querySelector<HTMLButtonElement>('#open-account')!.click()
    const review = '[aria-labelledby="playlist-creation-conflicts-heading"]'
    await vi.waitFor(() => expect(mount.querySelector(review)?.textContent).toContain('Server mix'))
    mount.querySelector<HTMLButtonElement>(`${review} [data-action="discard"]`)!.click()
    await vi.waitFor(() => expect(mount.querySelector('#playlist-discard')).toBeNull())
    expect(invoke).toHaveBeenCalledWith('resolve_playlist_creation', { operationId: 'discard', action: 'discard' })
    expect(invoke).not.toHaveBeenCalledWith('sync_snapshot', expect.anything())
    mount.querySelector<HTMLButtonElement>(`${review} [data-action="retry"]`)!.click()
    await vi.waitFor(() => expect(mount.querySelector(review)).toBeNull())
    expect(invoke).toHaveBeenCalledWith('resolve_playlist_creation', { operationId: 'retry', action: 'retry' })
    expect(invoke).toHaveBeenCalledWith('sync_snapshot', expect.anything())
  })

  it('clears the last discarded draft when there is no server snapshot', async () => {
    const fallback = vi.mocked(invoke).getMockImplementation()!
    const unavailable = vi.fn().mockRejectedValue('SERVER_UNREACHABLE')
    let discarded = false
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'playlist_page') {
        if (discarded) return unavailable()
        return { items: [{ id: 'draft', title: 'Local mix', revision: 1, item_count: 0, creation_status: 'conflict' }],
          next_cursor: null, cached: true }
      }
      if (command === 'playlist_creation_conflicts') {
        return discarded ? [] : [{ op_id: 'operation', title: 'Local mix', server_title: null }]
      }
      if (command === 'resolve_playlist_creation') {
        discarded = true
        return null
      }
      return fallback(command, args)
    })
    await signIn()
    await vi.waitFor(() => expect(mount.querySelector('#playlist-draft')).not.toBeNull())
    mount.querySelector<HTMLButtonElement>('#open-account')!.click()
    const discard = '[aria-labelledby="playlist-creation-conflicts-heading"] [data-action="discard"]'
    await vi.waitFor(() => expect(mount.querySelector(discard)).not.toBeNull())
    mount.querySelector<HTMLButtonElement>(discard)!.click()
    await vi.waitFor(() => expect(mount.querySelector('#playlist-draft')).toBeNull())
  })

  it('reviews a like conflict against the displayed revision', async () => {
    const fallback = vi.mocked(invoke).getMockImplementation()!
    let resolved = false
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'like_conflicts') return resolved ? [] : [{
        recording_id: recording.recording.id, title: 'Moonlit Signal', active: true, current_active: false, current_revision: 4,
      }]
      if (command === 'resolve_like') { resolved = true; return null }
      return fallback(command, args)
    })
    await signIn()
    mount.querySelector<HTMLButtonElement>('#open-account')!.click()
    const review = '[aria-labelledby="like-conflicts-heading"]'
    await vi.waitFor(() => expect(mount.querySelector(review)?.textContent).toContain('Moonlit Signal'))
    expect(mount.querySelector(review)?.textContent).toContain('Server: not liked')
    mount.querySelector<HTMLButtonElement>(`${review} button`)!.click()
    await vi.waitFor(() => expect(mount.querySelector(review)).toBeNull())
    expect(invoke).toHaveBeenCalledWith('resolve_like', { recordingId: recording.recording.id, revision: 4 })
  })

  it('lets the user confirm a conflicted removal against the displayed revision', async () => {
    const fallback = vi.mocked(invoke).getMockImplementation()!
    let resolved = false
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'playlist_removal_conflicts') return resolved ? [] : [{
        op_id: 'removal', item_id: 'position', action: 'remove', playlist_title: 'Desk Mix', track_title: 'Moonlit Signal', current_revision: 4,
      }]
      if (command === 'resolve_playlist_removal') {
        resolved = true
        return null
      }
      return fallback(command, args)
    })
    await signIn()
    mount.querySelector<HTMLButtonElement>('#open-account')!.click()
    const review = '[aria-labelledby="playlist-conflicts-heading"]'
    await vi.waitFor(() => expect(mount.querySelector(review)?.textContent).toContain('Moonlit Signal'))
    expect(mount.querySelector(review)?.textContent).toContain('Desk Mix')
    const confirm = [...mount.querySelectorAll<HTMLButtonElement>(`${review} button`)]
      .find(button => button.textContent?.includes('Confirm removal'))
    confirm!.click()
    await vi.waitFor(() => expect(mount.querySelector(review)).toBeNull())
    expect(invoke).toHaveBeenCalledWith('resolve_playlist_removal', { operationId: 'removal', revision: 4 })
    expect(invoke).toHaveBeenCalledWith('sync_snapshot', expect.anything())
  })

  it('cancels deletion without a server copy and confirms deletion on the displayed revision', async () => {
    const fallback = vi.mocked(invoke).getMockImplementation()!
    const playlist = { id: 'existing', title: 'Updated mix', revision: 5, item_count: 0 }
    let hidden = false
    let conflicts = [
      { op_id: 'gone', action: 'delete', playlist_id: 'removed', playlist_title: null, current_revision: null },
      { op_id: 'retry', action: 'delete', playlist_id: playlist.id, playlist_title: playlist.title, current_revision: 5 },
    ]
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'playlist_page') return { items: hidden ? [] : [playlist], next_cursor: null, cached: false }
      if (command === 'playlist_removal_conflicts') return conflicts
      if (command === 'resolve_playlist_removal') {
        const { operationId } = args as { operationId: string }
        conflicts = conflicts.filter(conflict => conflict.op_id !== operationId)
        if (operationId === 'retry') hidden = true
        return null
      }
      return fallback(command, args)
    })
    await signIn()
    await vi.waitFor(() => expect(mount.querySelector('#playlist-existing')).not.toBeNull())
    mount.querySelector<HTMLButtonElement>('#open-account')!.click()
    const review = '[aria-labelledby="playlist-conflicts-heading"]'
    await vi.waitFor(() => expect(mount.querySelector(review)?.textContent).toContain('Updated mix'))
    expect(mount.querySelector(review)?.textContent).toContain('Current playlist revision 5')
    const buttons = (text: string) => [...mount.querySelectorAll<HTMLButtonElement>(`${review} button`)]
      .filter(button => button.textContent?.includes(text))
    expect(buttons('Confirm playlist deletion')).toHaveLength(1)
    buttons('Cancel playlist deletion')[0]!.click()
    await vi.waitFor(() => expect(buttons('Cancel playlist deletion')).toHaveLength(1))
    expect(invoke).toHaveBeenCalledWith('resolve_playlist_removal', { operationId: 'gone', revision: null })
    expect(invoke).not.toHaveBeenCalledWith('sync_snapshot', expect.anything())
    buttons('Confirm playlist deletion')[0]!.click()
    await vi.waitFor(() => expect(mount.querySelector('#playlist-existing')).toBeNull())
    expect(invoke).toHaveBeenCalledWith('resolve_playlist_removal', { operationId: 'retry', revision: 5 })
    expect(invoke).toHaveBeenCalledWith('sync_snapshot', expect.anything())
  })

  it('lets the user cancel a conflicted move without resending it against the new revision', async () => {
    const fallback = vi.mocked(invoke).getMockImplementation()!
    let resolved = false
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'playlist_removal_conflicts') return resolved ? [] : [{
        op_id: 'move', item_id: 'position', action: 'move', playlist_title: 'Desk Mix', track_title: 'Moonlit Signal', current_revision: 4,
      }]
      if (command === 'resolve_playlist_removal') {
        resolved = true
        return null
      }
      return fallback(command, args)
    })
    await signIn()
    mount.querySelector<HTMLButtonElement>('#open-account')!.click()
    const review = '[aria-labelledby="playlist-conflicts-heading"]'
    await vi.waitFor(() => expect(mount.querySelector(review)?.textContent).toContain('Cancel move'))
    const buttons = mount.querySelectorAll<HTMLButtonElement>(`${review} button`)
    expect(buttons).toHaveLength(1)
    buttons[0]!.click()
    await vi.waitFor(() => expect(mount.querySelector(review)).toBeNull())
    expect(invoke).toHaveBeenCalledWith('resolve_playlist_removal', { operationId: 'move', revision: null })
  })
})
