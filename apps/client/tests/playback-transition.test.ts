import type { AudioSnapshot, DiscoveryTrack } from '../src/shared/platform'
import { invoke } from '@tauri-apps/api/core'
import { describe, expect, it, vi } from 'vitest'
import { notify } from '../src/shared/ui'
import { enter, mount, signIn, submit } from './support/authHarness'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn(), isTauri: () => true }))

const tracks: DiscoveryTrack[] = [
  { id: '10', title: 'First Song', artist: { id: '1', name: 'First Artist', artwork: null }, album: null, duration_ms: 180000, explicit: false },
  { id: '11', title: 'Second Song', artist: { id: '2', name: 'Second Artist', artwork: null }, album: null, duration_ms: 210000, explicit: false },
]
const audio = (title: string, duration_ms: number): AudioSnapshot => ({ title, state: 'playing', position_ms: 32000, duration_ms, can_seek: true, volume: 0.6 })
const idle: AudioSnapshot = { title: null, state: 'idle', position_ms: 0, duration_ms: null, can_seek: false, volume: 0.6 }

describe('track transition', () => {
  it('immediately presents the next track and stops the previous audio before waiting for a source', async () => {
    const fallback = vi.mocked(invoke).getMockImplementation()!
    let current: AudioSnapshot = idle
    let finish!: (value: AudioSnapshot) => void
    const delayed = new Promise<AudioSnapshot>(resolve => { finish = resolve })
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'catalog_discovery') return { artists: [], albums: [], tracks, partial: false, next_offset: null }
      if (command === 'search_music') {
        const { query, provider } = args as { query: string; provider: string }
        return tracks.filter(track => query === `${track.artist.name} ${track.title}`).map(track => ({
          provider, external_id: track.id, title: track.title, channel: track.artist.name, duration_ms: track.duration_ms,
        }))
      }
      if (command === 'audio_control') {
        if ((args as { action: { kind: string } }).action.kind === 'stop') current = idle
        return current
      }
      if (command === 'audio_open_external') {
        if ((args as { externalId: string }).externalId === '11') current = await delayed
        else current = audio('First Song', 180000)
        return current
      }
      return fallback(command, args)
    })
    await signIn()
    enter('#catalog-query', 'songs')
    submit('#catalog-search')
    const first = '#catalog-discovery [aria-label="Play First Song"]'
    await vi.waitFor(() => expect(mount.querySelector<HTMLButtonElement>(first)?.disabled).toBe(false))
    mount.querySelector<HTMLButtonElement>(first)!.click()
    const next = '#local-player [aria-label="Next track"]'
    await vi.waitFor(() => expect(mount.querySelector<HTMLButtonElement>(next)?.disabled).toBe(false))
    const offset = vi.mocked(invoke).mock.calls.length
    mount.querySelector<HTMLButtonElement>(next)!.click()
    try {
      await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith('audio_open_external', expect.objectContaining({ externalId: '11' })))
      const player = mount.querySelector('#local-player')!
      expect(player.textContent).toContain('Second Song')
      expect(player.textContent).toContain('Second Artist')
      expect(player.textContent).not.toContain('First Song')
      expect(player.querySelector('[role="status"]')).toBeNull()
      expect(player.querySelector('[role="alert"]')).toBeNull()
      expect(player.textContent).not.toContain('Preparing audio')
      expect(player.getAttribute('aria-busy')).toBe('true')
      const progress = player.querySelector<HTMLInputElement>('#audio-position')!
      expect(progress.value).toBe('0')
      expect(progress.max).toBe('210000')
      expect(progress.disabled).toBe(true)
      expect(current.state).toBe('idle')
      const calls = vi.mocked(invoke).mock.calls.slice(offset)
      const stopIndex = calls.findIndex(([command, args]) => command === 'audio_control' && (args as { action: { kind: string } }).action.kind === 'stop')
      const openIndex = calls.findIndex(([command]) => command === 'audio_open_external')
      expect(stopIndex).toBeGreaterThanOrEqual(0)
      expect(openIndex).toBeGreaterThan(stopIndex)
      // Visible rows can prefetch credits before playback. Switching tracks
      // must reuse those credits, never reload the list or block audio.
      const details = { request: { scope: 'recording', id: '11', offset: 0 } }
      const metadataCalls = calls.filter(([command]) => command === 'catalog_discovery')
      for (const call of metadataCalls) expect(call).toEqual(['catalog_discovery', details])
      const allDetails = vi.mocked(invoke).mock.calls.filter(([command, args]) =>
        command === 'catalog_discovery' && (args as { request?: { id?: string; scope?: string } })?.request?.id === '11'
        && (args as { request?: { scope?: string } })?.request?.scope === 'recording')
      expect(allDetails).toHaveLength(1)
      const detailsIndex = calls.findIndex(([command]) => command === 'catalog_discovery')
      if (detailsIndex !== -1) expect(detailsIndex).toBeGreaterThan(stopIndex)
    } finally {
      finish({ ...audio('Second Song', 210000), position_ms: 0 })
    }
    await vi.waitFor(() => expect(mount.querySelector<HTMLButtonElement>('#local-player [aria-label="Pause"]')?.disabled).toBe(false))
    expect(mount.querySelector('#local-player')?.textContent).toContain('Second Song')
    expect(mount.querySelector('#local-player')?.hasAttribute('aria-busy')).toBe(false)
  })

  it('reports playback failures outside the player without adding a status row', async () => {
    const fallback = vi.mocked(invoke).getMockImplementation()!
    const toast = vi.spyOn(notify, 'error').mockImplementation(() => {})
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'catalog_discovery') return { artists: [], albums: [], tracks: [tracks[0]], partial: false, next_offset: null }
      if (command === 'search_music') return []
      if (command === 'audio_control') return idle
      return fallback(command, args)
    })
    try {
      await signIn()
      enter('#catalog-query', 'songs')
      submit('#catalog-search')
      const first = '#catalog-discovery [aria-label="Play First Song"]'
      await vi.waitFor(() => expect(mount.querySelector<HTMLButtonElement>(first)?.disabled).toBe(false))
      mount.querySelector<HTMLButtonElement>(first)!.click()
      await vi.waitFor(() => expect(toast).toHaveBeenCalledWith('Could not obtain supported audio from the source.'))
      const player = mount.querySelector('#local-player')!
      expect(player.textContent).toContain('First Song')
      expect(player.textContent).not.toContain('Could not obtain supported audio')
      expect(player.querySelector('[role="status"], [role="alert"]')).toBeNull()
      expect(toast).toHaveBeenCalledTimes(1)
    } finally {
      toast.mockRestore()
    }
  })
})
