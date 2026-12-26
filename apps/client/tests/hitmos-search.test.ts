import { invoke } from '@tauri-apps/api/core'
import { describe, expect, it, vi } from 'vitest'
import { enter, mount, signIn, submitAudioSearch } from './support/authHarness'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn(), isTauri: () => true }))

describe('active audio providers', () => {
  it('keeps manual external search separate from automatic Hitmo selection', async () => {
    const fallback = vi.mocked(invoke).getMockImplementation()!
    const base = { external_id: '123', channel: 'Artist', duration_ms: 90000 }
    const soundcloud = { ...base, provider: 'soundcloud', title: 'SoundCloud track' }
    const audio = { title: soundcloud.title, state: 'playing', position_ms: 0, duration_ms: 90000, can_seek: true, volume: 0.6 }
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'catalog_page') return { items: [], next_cursor: null }
      if (command === 'search_music') {
        const { provider } = args as { provider: string }
        if (provider === 'soundcloud') return [soundcloud]
        return []
      }
      if (command === 'lookup_music_sources') return []
      if (command === 'audio_open_external' || command === 'audio_control') return audio
      return fallback(command, args)
    })
    await signIn()
    enter('#catalog-query', 'fixture')
    await submitAudioSearch()
    await vi.waitFor(() => expect(mount.querySelector('#external-search')?.textContent).toContain(soundcloud.title))
    expect(invoke).not.toHaveBeenCalledWith('search_music', { provider: 'hitmos_fm', query: 'fixture' })
    expect(invoke).toHaveBeenCalledWith('lookup_music_sources', { provider: 'soundcloud', externalKeys: ['123'] })
    mount.querySelector<HTMLButtonElement>('[aria-label="Play SoundCloud track from SoundCloud"]')!.click()
    await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith('audio_open_external', { provider: 'soundcloud', externalId: '123', title: soundcloud.title, durationMs: soundcloud.duration_ms }))
  })
})
