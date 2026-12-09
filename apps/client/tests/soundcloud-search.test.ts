import { invoke } from '@tauri-apps/api/core'
import { describe, expect, it, vi } from 'vitest'
import { nextTick } from 'vue'
import { soundCloudWidgetUrl } from '../src/shared/platform'
import { enter, mount, signIn, submit } from './support/authHarness'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn(), isTauri: () => true }))

describe('SoundCloud search', () => {
  it('opens only the official widget and clears it when the query changes', async () => {
    const fallback = vi.mocked(invoke).getMockImplementation()!
    const track = { title: 'Cloud track', uploader: 'Artist', permalink: 'https://soundcloud.com/artist/track', duration_ms: 90000 }
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'catalog_page') return { items: [], next_cursor: null }
      if (command === 'search_soundcloud') return [track]
      return fallback(command, args)
    })
    await signIn()
    enter('#catalog-query', 'cloud')
    submit('#catalog-search')
    await vi.waitFor(() => expect(mount.querySelector('#search-soundcloud')).not.toBeNull())
    mount.querySelector<HTMLButtonElement>('#search-soundcloud')!.click()
    await vi.waitFor(() => expect(mount.querySelector('#soundcloud-search')?.textContent).toContain(track.title))
    expect(invoke).toHaveBeenCalledWith('search_soundcloud', { query: 'cloud' })
    expect(mount.querySelector('#soundcloud-search iframe')).toBeNull()
    mount.querySelector<HTMLButtonElement>('[aria-label="Play Cloud track from SoundCloud"]')!.click()
    await nextTick()
    const frame = mount.querySelector<HTMLIFrameElement>('#soundcloud-search iframe')!
    const url = new URL(frame.src)
    expect(url.origin).toBe('https://w.soundcloud.com')
    expect(url.searchParams.get('url')).toBe(track.permalink)
    expect(url.searchParams.get('download')).toBe('false')
    expect(invoke).not.toHaveBeenCalledWith('audio_open_external', expect.anything())
    enter('#catalog-query', 'other')
    submit('#catalog-search')
    await vi.waitFor(() => expect(mount.querySelector('#soundcloud-search iframe')).toBeNull())
  })

  it('rejects arbitrary embed URLs and private query parameters', () => {
    expect(soundCloudWidgetUrl('https://soundcloud.com.evil.test/a/b')).toBeUndefined()
    expect(soundCloudWidgetUrl('https://soundcloud.com/a/b?secret_token=x')).toBeUndefined()
    expect(soundCloudWidgetUrl('javascript:alert(1)')).toBeUndefined()
  })
})
