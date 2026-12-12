import { invoke } from '@tauri-apps/api/core'
import { describe, expect, it, vi } from 'vitest'
import { enter, mount, signIn, submit } from './support/authHarness'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn(), isTauri: () => true }))

describe('hitmos native providers', () => {
  it('skips the retired Hitmoz search and opens Hitmos.fm through the common player', async () => {
    const fallback = vi.mocked(invoke).getMockImplementation()!
    const base = { external_id: '123', channel: 'Artist', duration_ms: 90000 }
    const hitmoz = { ...base, provider: 'hitmoz', title: 'HTML track' }
    const hitmos = { ...base, provider: 'hitmos_fm', title: 'RSC track' }
    const audio = { title: hitmos.title, state: 'playing', position_ms: 0, duration_ms: 90000, can_seek: true, volume: 0.6 }
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'catalog_page') return { items: [], next_cursor: null }
      if (command === 'search_music') {
        const { provider } = args as { provider: string }
        if (provider === 'hitmoz') return [hitmoz]
        if (provider === 'hitmos_fm') return [hitmos]
        return []
      }
      if (command === 'lookup_music_sources') return []
      if (command === 'audio_open_external' || command === 'audio_control') return audio
      return fallback(command, args)
    })
    await signIn()
    enter('#catalog-query', 'fixture')
    submit('#catalog-search')
    await vi.waitFor(() => expect(mount.querySelector('#external-search')?.textContent).toContain(hitmos.title))
    expect(mount.querySelector('#external-search')?.textContent).not.toContain(hitmoz.title)
    expect(invoke).not.toHaveBeenCalledWith('search_music', { provider: 'hitmoz', query: 'fixture' })
    expect(invoke).not.toHaveBeenCalledWith('lookup_music_sources', { provider: 'hitmoz', externalKeys: ['123'] })
    expect(invoke).toHaveBeenCalledWith('lookup_music_sources', { provider: 'hitmos_fm', externalKeys: ['123'] })
    mount.querySelector<HTMLButtonElement>('[aria-label="Play RSC track from Hitmos.fm"]')!.click()
    await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith('audio_open_external', { provider: 'hitmos_fm', externalId: '123', title: hitmos.title }))
  })
})
