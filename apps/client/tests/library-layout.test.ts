import { describe, expect, it, vi } from 'vitest'
import { nextTick } from 'vue'
import { mount, mountApp, signIn, unmountApp } from './support/authHarness'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn(), isTauri: () => true }))

describe('library layout', () => {
  it('collapses the media library without moving Home, and restores the preference', async () => {
    await signIn()
    const library = '#media-library'
    const toggle = '#toggle-media-library'
    expect(mount.querySelector(`${library} [aria-label="Home"]`)).toBeNull()
    expect(mount.querySelector('header [aria-label="Home"]')).not.toBeNull()
    expect(mount.querySelector(toggle)?.getAttribute('aria-expanded')).toBe('false')
    expect(mount.querySelector('[data-library-layout]')?.getAttribute('data-library-layout')).toBe('compact')
    mount.querySelector<HTMLButtonElement>(toggle)!.click()
    await nextTick()
    expect(mount.querySelector(toggle)?.getAttribute('aria-expanded')).toBe('true')
    expect(mount.querySelector('#library-search')).not.toBeNull()
    expect(mount.querySelector('#library-content #library-search')).toBeNull()
    expect(mount.querySelector(`${library} section`)).toBeNull()
    expect(mount.querySelector(`${library} #library-new-playlist`)).toBeNull()
    expect(mount.querySelector('main #library-new-playlist')).toBeNull()
    mount.querySelector<HTMLButtonElement>('#open-library')!.click()
    await vi.waitFor(() => expect(mount.querySelector('main #library-albums-card button')).not.toBeNull())
    expect(location.hash).toBe('#/library')
    expect(mount.querySelector('main #library-new-playlist')).toBeNull()
    expect(mount.querySelector('#local-player')).not.toBeNull()
    const libraryTab = (name: string) => Array.from(mount.querySelectorAll<HTMLButtonElement>('main nav button')).find(button => button.textContent?.trim() === name)
    mount.querySelector<HTMLButtonElement>('#library-albums-card button')!.click()
    await vi.waitFor(() => expect(location.hash).toBe('#/library/albums'))
    expect(mount.querySelector('main #library-new-playlist')).toBeNull()
    libraryTab('Artists')!.click()
    await vi.waitFor(() => expect(location.hash).toBe('#/library/artists'))
    location.hash = '#/library/saved-albums'
    await vi.waitFor(() => expect(location.hash).toBe('#/library/albums'))
    libraryTab('Playlists')!.click()
    await vi.waitFor(() => expect(location.hash).toBe('#/library/playlists'))
    expect(mount.querySelector('main #library-new-playlist')).not.toBeNull()

    mount.querySelector<HTMLButtonElement>(toggle)!.click()
    await nextTick()
    expect(mount.querySelector(toggle)?.getAttribute('aria-expanded')).toBe('false')
    expect(mount.querySelector(`${library} #library-playlists`)).toBeNull()
    expect(mount.querySelector('[data-library-layout]')?.getAttribute('data-library-layout')).toBe('compact')

    unmountApp()
    mountApp()
    await vi.waitFor(() => expect(mount.querySelector('#auth-username')).not.toBeNull())
    await signIn()
    expect(mount.querySelector(toggle)?.getAttribute('aria-expanded')).toBe('false')
    expect(mount.querySelector(`${library} #library-liked-tracks`)).not.toBeNull()
    mount.querySelector<HTMLButtonElement>(toggle)!.click()
    await nextTick()
    Array.from(mount.querySelectorAll<HTMLButtonElement>(`${library} button`)).find(button => button.textContent?.trim() === 'Albums')!.click()
    await nextTick()
    expect(mount.querySelector(toggle)?.getAttribute('aria-expanded')).toBe('true')
    expect(mount.querySelector(`${library} #library-playlists`)).toBeNull()
    expect(mount.querySelector(`${library} #library-albums`)).toBeNull()
  })
})
