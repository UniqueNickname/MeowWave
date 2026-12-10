import type { ExternalTrack } from '../src/shared/platform'
import { invoke } from '@tauri-apps/api/core'
import { describe, expect, it, vi } from 'vitest'
import { exactRecordingQuery, sameRecording } from '../src/features/discover-music/model/recordingIdentity'
import { enter, mount, signIn, submit } from './support/authHarness'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn(), isTauri: () => true }))

const original: ExternalTrack = { provider: 'youtube', external_id: 'abcdefghijk', title: 'Artist - Song (Official Audio)', channel: 'Artist - Topic', duration_ms: 180000 }
const copy: ExternalTrack = { provider: 'hitmoz', external_id: '123', title: 'Song', channel: 'Artist', duration_ms: 182000 }

describe('recording-first discovery', () => {
  it('only groups compatible artist, title and duration without erasing versions', () => {
    expect(sameRecording(original, copy)).toBe(true)
    expect(sameRecording(copy, { ...copy, title: 'Song (Live)' })).toBe(false)
    expect(sameRecording(copy, { ...copy, title: 'Song (Remix)' })).toBe(false)
    expect(sameRecording(copy, { ...copy, channel: 'Another artist' })).toBe(false)
    expect(sameRecording(copy, { ...copy, duration_ms: 205000 })).toBe(false)
    expect(sameRecording(copy, { ...copy, duration_ms: null })).toBe(false)
    expect(exactRecordingQuery('Artist - Song', original)).toBe(true)
    expect(exactRecordingQuery('Artist', original)).toBe(false)
  })

  it('skips unavailable audio and stops at the first available exact match', async () => {
    const fallback = vi.mocked(invoke).getMockImplementation()!
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'search_music') {
        const { provider } = args as { provider: string }
        if (provider === 'youtube_music' || provider === 'youtube') return [original, { ...original, external_id: 'ABCDEFGHIJK', title: 'Unrelated' }]
        if (provider === 'hitmoz') return [copy, { ...copy, external_id: '124', title: 'Unrelated' }]
        if (provider === 'hitmos_fm') return [{ ...copy, provider: 'hitmos_fm', external_id: '125' }]
        return []
      }
      if (command === 'check_music_source') return (args as { provider: string }).provider === 'hitmos_fm'
      return fallback(command, args)
    })
    await signIn()
    enter('#catalog-query', 'Artist - Song')
    submit('#catalog-search')
    await vi.waitFor(() => expect(mount.querySelector('#external-search')?.getAttribute('aria-busy')).toBe('false'))
    expect(mount.querySelector('#external-search [aria-label="Play Song from Hitmos.fm"]')).not.toBeNull()
    expect(mount.querySelector('#external-search')?.textContent).not.toContain('Official Audio')
    expect(invoke).not.toHaveBeenCalledWith('search_music', { provider: 'youtube_music', query: 'Artist - Song' })
    expect(invoke).not.toHaveBeenCalledWith('search_music', { provider: 'youtube', query: 'Artist - Song' })
    expect(invoke).not.toHaveBeenCalledWith('check_music_source', { provider: 'hitmoz', externalId: '124' })
    expect(invoke).not.toHaveBeenCalledWith('check_music_source', { provider: 'youtube', externalId: 'ABCDEFGHIJK' })
    expect(vi.mocked(invoke).mock.calls.filter(([command]) => command === 'check_music_source')).toHaveLength(2)
  })

  it('keeps only one checked copy and retains a distinct live version in broad search', async () => {
    const fallback = vi.mocked(invoke).getMockImplementation()!
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'search_music') {
        const { provider } = args as { provider: string }
        if (provider === 'youtube_music') return [original]
        if (provider === 'hitmoz') return [copy, { ...copy, external_id: '124', title: 'Song (Live)' }]
        return []
      }
      return fallback(command, args)
    })
    await signIn()
    enter('#catalog-query', 'Artist')
    submit('#catalog-search')
    await vi.waitFor(() => expect(mount.querySelector('#external-search')?.getAttribute('aria-busy')).toBe('false'))
    expect(mount.querySelectorAll('#external-search li')).toHaveLength(2)
    expect(mount.querySelector('#external-search')?.textContent).toContain('Song (Live)')
    expect(invoke).not.toHaveBeenCalledWith('check_music_source', { provider: 'youtube', externalId: original.external_id })
  })
  it('uses YouTube only when every higher-priority provider has no playable exact match', async () => {
    const fallback = vi.mocked(invoke).getMockImplementation()!
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'search_music') {
        const { provider } = args as { provider: string }
        if (provider === 'hitmoz') return [copy]
        if (provider === 'youtube') return [original]
        return []
      }
      if (command === 'check_music_source') return (args as { provider: string }).provider === 'youtube'
      return fallback(command, args)
    })
    await signIn()
    enter('#catalog-query', 'Artist - Song')
    submit('#catalog-search')
    await vi.waitFor(() => expect(mount.querySelector('#external-search')?.getAttribute('aria-busy')).toBe('false'))
    expect(mount.querySelector('#external-search [aria-label="Play Artist - Song (Official Audio) from YouTube"]')).not.toBeNull()
    expect(vi.mocked(invoke).mock.calls.filter(([command]) => command === 'search_music').map(([, args]) => (args as { provider: string }).provider)).toEqual([
      'hitmoz', 'hitmos_fm', 'soundcloud', 'youtube_music', 'youtube',
    ])
  })
})
