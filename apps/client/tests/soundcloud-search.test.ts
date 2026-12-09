import { invoke } from '@tauri-apps/api/core'
import { describe, expect, it, vi } from 'vitest'
import { nextTick } from 'vue'
import { enter, mount, recording, signIn, submit } from './support/authHarness'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn(), isTauri: () => true }))

describe('soundcloud native discovery', () => {
  it('keeps provider namespaces distinct and plays using the common native player', async () => {
    const fallback = vi.mocked(invoke).getMockImplementation()!
    const track = { provider: 'soundcloud', external_id: '12345678901', title: 'Cloud track', channel: 'Artist', duration_ms: 90000 }
    const youtube = { ...track, provider: 'youtube', title: 'Video track' }
    const audio = { title: track.title, state: 'playing', position_ms: 0, duration_ms: 90000, can_seek: true, volume: 0.6 }
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'catalog_page') return { items: [], next_cursor: null }
      if (command === 'search_music') return (args as { provider: string }).provider === 'soundcloud' ? [track] : [youtube]
      if (command === 'lookup_music_sources') return []
      if (command === 'audio_open_external' || command === 'audio_control') return audio
      return fallback(command, args)
    })
    await signIn()
    enter('#catalog-query', 'cloud')
    submit('#catalog-search')
    await vi.waitFor(() => expect(mount.querySelector('#search-all-music')).not.toBeNull())
    mount.querySelector<HTMLButtonElement>('#search-all-music')!.click()
    await vi.waitFor(() => expect(mount.querySelector('#external-search')?.textContent).toContain(track.title))
    expect(mount.querySelector('#external-search')?.textContent).toContain(youtube.title)
    expect(invoke).toHaveBeenCalledWith('lookup_music_sources', { provider: 'soundcloud', externalKeys: [track.external_id] })
    expect(invoke).toHaveBeenCalledWith('lookup_music_sources', { provider: 'youtube', externalKeys: [track.external_id] })
    const play = mount.querySelector<HTMLButtonElement>('[aria-label="Play Cloud track from SoundCloud"]')!
    expect(play.disabled).toBe(false)
    play.click()
    await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith('audio_open_external', { provider: 'soundcloud', externalId: track.external_id, title: track.title }))
    expect(mount.querySelector('iframe')).toBeNull()
  })

  it('publishes SoundCloud identity through the shared catalog flow', async () => {
    const fallback = vi.mocked(invoke).getMockImplementation()!
    const track = { provider: 'soundcloud', external_id: '12345678901', title: 'Cloud track', channel: 'Uploader', duration_ms: 90000 }
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'catalog_page') return { items: [], next_cursor: null }
      if (command === 'search_music') return [track]
      if (command === 'lookup_music_sources') return []
      if (command === 'publish_external_recording') return { ...recording.recording, title: track.title }
      return fallback(command, args)
    })
    await signIn()
    enter('#catalog-query', 'cloud')
    submit('#catalog-search')
    await vi.waitFor(() => expect(mount.querySelector('#search-soundcloud')).not.toBeNull())
    mount.querySelector<HTMLButtonElement>('#search-soundcloud')!.click()
    await vi.waitFor(() => expect(mount.querySelector('[aria-label="Add Cloud track to catalog"]')).not.toBeNull())
    mount.querySelector<HTMLButtonElement>('[aria-label="Add Cloud track to catalog"]')!.click()
    await nextTick()
    enter('#external-artist', 'Artist')
    submit('#publish-external-recording')
    await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith('publish_external_recording', {
      operationId: expect.any(String),
      input: { title: track.title, artists: ['Artist'], duration_ms: 90000, version_kind: 'unknown', source: { provider: 'soundcloud', external_key: track.external_id } },
    }))
  })
})
