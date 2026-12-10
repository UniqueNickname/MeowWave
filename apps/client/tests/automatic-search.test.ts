import { invoke } from '@tauri-apps/api/core'
import { describe, expect, it, vi } from 'vitest'
import { enter, mount, signIn, submit } from './support/authHarness'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn(), isTauri: () => true }))

describe('automatic provider search', () => {
  it('displays the first batch immediately and ignores a superseded request', async () => {
    const fallback = vi.mocked(invoke).getMockImplementation()!
    const oldTrack = { provider: 'youtube', external_id: 'abcdefghijk', title: 'First batch', channel: 'Artist', duration_ms: 180000 }
    const staleTrack = { ...oldTrack, external_id: 'ABCDEFGHIJK', title: 'Stale batch' }
    const newTrack = { ...oldTrack, external_id: '0123456789A', title: 'Current batch' }
    let finish: ((tracks: typeof oldTrack[]) => void) | undefined
    const pending = new Promise<typeof oldTrack[]>((resolve) => { finish = resolve })
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'search_music') {
        const { provider, query } = args as { provider: string; query: string }
        if (query === 'old' && provider === 'youtube_music') return [oldTrack]
        if (query === 'old' && provider === 'youtube') return pending
        if (query === 'new' && provider === 'youtube_music') return [newTrack]
        return []
      }
      return fallback(command, args)
    })
    try {
      await signIn()
      enter('#catalog-query', 'old')
      submit('#catalog-search')
      await vi.waitFor(() => expect(mount.querySelector('#external-search')?.textContent).toContain(oldTrack.title))
      await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith('search_music', { provider: 'youtube', query: 'old' }))
      expect(mount.querySelector('#external-search')?.getAttribute('aria-busy')).toBe('true')
      expect(mount.querySelector('#search-all-music')).toBeNull()
      expect(mount.querySelector('#external-search')?.textContent).not.toContain('No matches found.')
      enter('#catalog-query', 'new')
      submit('#catalog-search')
      await vi.waitFor(() => expect(mount.querySelector('#external-search')?.textContent).not.toContain(oldTrack.title))
      expect(invoke).not.toHaveBeenCalledWith('search_music', { provider: 'youtube_music', query: 'new' })
      finish?.([staleTrack])
      await vi.waitFor(() => expect(mount.querySelector('#external-search')?.textContent).toContain(newTrack.title))
      await vi.waitFor(() => expect(mount.querySelector('#external-search')?.getAttribute('aria-busy')).toBe('false'))
      expect(mount.querySelector('#external-search')?.textContent).not.toContain(staleTrack.title)
      expect(invoke).not.toHaveBeenCalledWith('search_music', { provider: 'soundcloud', query: 'old' })
      const searches = vi.mocked(invoke).mock.calls.filter(([command]) => command === 'search_music').map(([, args]) => args)
      expect(searches).toEqual([
        { provider: 'youtube_music', query: 'old' },
        { provider: 'youtube', query: 'old' },
        { provider: 'youtube_music', query: 'new' },
        { provider: 'youtube', query: 'new' },
        { provider: 'soundcloud', query: 'new' },
        { provider: 'hitmoz', query: 'new' },
        { provider: 'hitmos_fm', query: 'new' },
      ])
      mount.querySelector<HTMLButtonElement>('[data-catalog-filter=artist]')!.click()
      await vi.waitFor(() => expect((mount.querySelector('#external-search') as HTMLElement).style.display).toBe('none'))
      mount.querySelector<HTMLButtonElement>('[data-catalog-filter=recording]')!.click()
      await vi.waitFor(() => expect((mount.querySelector('#external-search') as HTMLElement).style.display).not.toBe('none'))
      expect(mount.querySelector('#external-search')?.textContent).toContain(newTrack.title)
      expect(vi.mocked(invoke).mock.calls.filter(([command]) => command === 'search_music')).toHaveLength(7)
    } finally {
      finish?.([])
    }
  })

  it('shows a single empty state only after all providers have finished', async () => {
    await signIn()
    enter('#catalog-query', 'no matches')
    submit('#catalog-search')
    await vi.waitFor(() => expect(mount.querySelector('#external-search')?.getAttribute('aria-busy')).toBe('false'))
    const statuses = [...mount.querySelectorAll('main [role="status"]')].filter(node => node.textContent?.includes('No matches found.'))
    expect(statuses).toHaveLength(1)
    expect(invoke).toHaveBeenCalledWith('search_music', { provider: 'soundcloud', query: 'no matches' })
  })
})
