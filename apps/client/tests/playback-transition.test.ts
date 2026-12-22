import type { AudioSnapshot, DiscoveryTrack } from '../src/shared/platform'
import { invoke } from '@tauri-apps/api/core'
import { describe, expect, it, vi } from 'vitest'
import { createApp, h } from 'vue'
import { isPlaybackBlocked, notify, UiModal } from '../src/shared/ui'
import { enter, mount, signIn, submit } from './support/authHarness'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn(), isTauri: () => true }))

const tracks: DiscoveryTrack[] = [
  { id: '10', title: 'First Song', artist: { id: '1', name: 'First Artist', artwork: null }, album: null, duration_ms: 180000, explicit: false },
  { id: '11', title: 'Second Song', artist: { id: '2', name: 'Second Artist', artwork: null }, album: null, duration_ms: 210000, explicit: false },
]
const audio = (title: string, duration_ms: number): AudioSnapshot => ({ title, state: 'playing', position_ms: 32000, duration_ms, can_seek: true, volume: 0.6 })
const idle: AudioSnapshot = { title: null, state: 'idle', position_ms: 0, duration_ms: null, can_seek: false, volume: 0.6 }

describe('track transition', () => {
  it('switches to a saved track while another source is being searched', async () => {
    const fallback = vi.mocked(invoke).getMockImplementation()!
    const release = { id: '36', title: 'Test Album', artist: tracks[0].artist, artwork: null }
    let current = idle
    let generation = 0
    let finish!: (value: unknown[]) => void
    const search = new Promise<unknown[]>(resolve => { finish = resolve })
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'catalog_discovery') return {
        artists: [], albums: [release], tracks: tracks.map(track => ({ ...track, album: release })), partial: false, next_offset: null,
      }
      if (command === 'download_list') return [{
        recording_id: 'saved-second', title: tracks[1].title, size_bytes: 4096,
        duration_ms: tracks[1].duration_ms, discovery_track_id: tracks[1].id,
      }]
      if (command === 'search_music') return search
      if (command === 'audio_control') {
        if ((args as { action: { kind: string } }).action.kind === 'stop') current = { ...idle, generation: ++generation }
        return current
      }
      if (command === 'audio_open_managed') {
        current = audio(tracks[1].title, tracks[1].duration_ms)
        return current
      }
      return fallback(command, args)
    })
    await signIn()
    enter('#catalog-query', 'songs')
    submit('#catalog-search')
    const album = () => mount.querySelector<HTMLButtonElement>('#catalog-discovery button:has([title="Test Album"])')
    await vi.waitFor(() => expect(album()).not.toBeNull())
    album()!.click()
    const start = () => mount.querySelector<HTMLButtonElement>('#collection-header-actions [aria-label="Play in order"]')
    await vi.waitFor(() => expect(start()?.disabled).toBe(false))
    start()!.click()
    try {
      await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith('search_music', expect.objectContaining({
        query: 'First Artist First Song', playbackGeneration: 1,
      })))
      expect(mount.querySelector('#local-player')?.textContent).toContain('Finding audio…')
      expect(mount.querySelector('#catalog-discovery [aria-label="Play First Song"]')?.getAttribute('aria-busy')).toBe('true')
      const second = mount.querySelector<HTMLButtonElement>('#catalog-discovery [aria-label="Play Second Song"]')
      expect(second?.disabled).toBe(false)
      second!.click()
      await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith('audio_open_managed', { recordingId: 'saved-second', generation: 2 }))
      await vi.waitFor(() => expect(mount.querySelector<HTMLButtonElement>('#local-player [aria-label="Pause"]')?.disabled).toBe(false))
    } finally {
      finish([{ provider: 'soundcloud', external_id: '10', title: tracks[0].title, channel: tracks[0].artist.name, duration_ms: tracks[0].duration_ms }])
    }
    await vi.waitFor(() => expect(mount.querySelector('#local-player')?.textContent).toContain('Second Song'))
    expect(invoke).not.toHaveBeenCalledWith('audio_open_external', expect.anything())
  })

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
      expect(player.querySelector('[role="status"]')?.textContent).toContain('Preparing audio…')
      expect(player.querySelector('[role="alert"]')).toBeNull()
      const progress = player.querySelector<HTMLInputElement>('#audio-position')!
      expect(progress.getAttribute('aria-busy')).toBe('true')
      expect(player.querySelector<HTMLButtonElement>('[aria-label="Previous track"]')?.disabled).toBe(false)
      expect(progress.value).toBe('0')
      expect(progress.max).toBe('210000')
      expect(progress.disabled).toBe(true)
      expect(current.state).toBe('idle')
      const calls = vi.mocked(invoke).mock.calls.slice(offset)
      const stopIndex = calls.findIndex(([command, args]) => command === 'audio_control' && (args as { action: { kind: string } }).action.kind === 'stop')
      const openIndex = calls.findIndex(([command]) => command === 'audio_open_external')
      expect(stopIndex).toBeGreaterThanOrEqual(0)
      expect(openIndex).toBeGreaterThan(stopIndex)
      // Visible rows can prefetch credits before playback. Source resolution
      // may additionally fetch verified aliases, but must not reload the list.
      const details = { request: { scope: 'recording', id: '11', offset: 0 } }
      const aliases = { request: { scope: 'recording_aliases', id: '11', offset: 0 } }
      const metadataCalls = calls.filter(([command]) => command === 'catalog_discovery')
      for (const call of metadataCalls) {
        expect([['catalog_discovery', details], ['catalog_discovery', aliases]]).toContainEqual(call)
      }
      expect(metadataCalls.filter(([, args]) => (args as { request: { scope: string } }).request.scope === 'recording_aliases')).toHaveLength(1)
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
    expect(mount.querySelector('#audio-position')?.hasAttribute('aria-busy')).toBe(false)
  })

  it('prepares the next album source while the first plays and opens it without a second search', async () => {
    const fallback = vi.mocked(invoke).getMockImplementation()!
    const release = { id: '36', title: 'Test Album', artist: tracks[0].artist, artwork: null }
    let current = idle
    let generation = 0
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'catalog_discovery') return {
        artists: [], albums: [release], tracks: tracks.map(track => ({ ...track, album: release })), partial: false, next_offset: null,
      }
      if (command === 'download_list') return []
      if (command === 'discovery_source_hint') return null
      if (command === 'remember_discovery_source') {
        if ((args as { candidate: { id: string } }).candidate.id === '11') throw new Error('test cache unavailable')
        return undefined
      }
      if (command === 'search_music') {
        const { query, provider } = args as { query: string; provider: string }
        return tracks.filter(track => query === `${track.artist.name} ${track.title}`).map(track => ({
          provider, external_id: track.id, title: track.title, channel: track.artist.name, duration_ms: track.duration_ms,
        }))
      }
      if (command === 'match_discovery_candidates') return (args as { tracks: unknown[] }).tracks
      if (command === 'check_music_source') return true
      if (command === 'audio_control') {
        if ((args as { action: { kind: string } }).action.kind === 'stop') current = { ...idle, generation: ++generation }
        return current
      }
      if (command === 'audio_open_external') {
        const track = tracks.find(track => track.id === (args as { externalId: string }).externalId)!
        current = { ...audio(track.title, track.duration_ms), generation }
        return current
      }
      return fallback(command, args)
    })
    await signIn()
    enter('#catalog-query', 'songs')
    submit('#catalog-search')
    const album = () => mount.querySelector<HTMLButtonElement>('#catalog-discovery button:has([title="Test Album"])')
    await vi.waitFor(() => expect(album()).not.toBeNull())
    album()!.click()
    const start = () => mount.querySelector<HTMLButtonElement>('#collection-header-actions [aria-label="Play in order"]')
    await vi.waitFor(() => expect(start()?.disabled).toBe(false))
    start()!.click()
    await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith('search_music', expect.objectContaining({
      query: 'Second Artist Second Song', playbackGeneration: 1,
    })))
    await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith('check_music_source', { provider: 'soundcloud', externalId: '11', operation: 'playback' }))
    await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith('remember_discovery_source', expect.objectContaining({
      candidate: expect.objectContaining({ id: '11' }),
    })))
    expect(current.title).toBe('First Song')
    expect(invoke).not.toHaveBeenCalledWith('audio_open_external', expect.objectContaining({ externalId: '11' }))
    const offset = vi.mocked(invoke).mock.calls.length
    const modalHost = document.createElement('div')
    document.body.append(modalHost)
    const modal = createApp({ render: () => h(UiModal, { dismissible: false, blur: true }) })
    modal.mount(modalHost)
    try {
      await vi.waitFor(() => expect(isPlaybackBlocked()).toBe(true))
      current = { ...current, state: 'ended', position_ms: tracks[0].duration_ms }
      await vi.waitFor(() => expect(mount.querySelector('#local-player [aria-label="Play"]')).not.toBeNull())
      expect(invoke).not.toHaveBeenCalledWith('audio_open_external', expect.objectContaining({ externalId: '11' }))
    } finally {
      modal.unmount()
      modalHost.remove()
    }
    expect(isPlaybackBlocked()).toBe(false)
    await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith('audio_open_external', expect.objectContaining({
      externalId: '11', generation: 2,
    })))
    expect(vi.mocked(invoke).mock.calls.slice(offset).filter(([command, args]) =>
      command === 'search_music' && (args as { playbackGeneration?: number }).playbackGeneration === 2)).toEqual([])
    await vi.waitFor(() => expect(mount.querySelector('#local-player')?.textContent).toContain('Second Song'))
  })

  it('keeps the failed track and its error visible in the player', async () => {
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
      expect(player.querySelector('[role="status"]')?.textContent).toContain('Could not obtain supported audio')
      expect(toast).toHaveBeenCalledTimes(1)
    } finally {
      toast.mockRestore()
    }
  })

  it('shows the actual shuffled next tracks in the right panel without changing the album order', async () => {
    const fallback = vi.mocked(invoke).getMockImplementation()!
    const random = vi.spyOn(Math, 'random').mockReturnValue(0.2)
    const artist = tracks[0].artist
    const release = { id: '83', title: 'Shuffle Fixture', artist, artwork: null }
    const albumTracks = Array.from({ length: 11 }, (_, index) => ({
      ...tracks[0], id: String(100 + index), title: `Shuffle song ${index}`, album: release,
    }))
    let current = idle
    let generation = 0
    const played: string[] = []
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'catalog_discovery') return { artists: [], albums: [release], tracks: albumTracks, partial: false, next_offset: null }
      if (command === 'download_list') return albumTracks.map(t => ({
        recording_id: `saved-${t.id}`, title: t.title, size_bytes: 4096,
        duration_ms: t.duration_ms, discovery_track_id: t.id,
      }))
      if (command === 'audio_control') {
        if ((args as { action: { kind: string } }).action.kind === 'stop') current = { ...idle, generation: ++generation }
        return current
      }
      if (command === 'audio_open_managed') {
        const track = albumTracks.find(track => `saved-${track.id}` === (args as { recordingId: string }).recordingId)!
        played.push(track.id)
        current = { ...audio(track.title, track.duration_ms), generation, track_id: `instance-${generation}` }
        return current
      }
      return fallback(command, args)
    })
    try {
      await signIn()
      enter('#catalog-query', 'shuffle')
      submit('#catalog-search')
      const album = () => mount.querySelector<HTMLButtonElement>('#catalog-discovery button:has([title="Shuffle Fixture"])')
      await vi.waitFor(() => expect(album()).not.toBeNull())
      album()!.click()
      const start = () => mount.querySelector<HTMLButtonElement>('#collection-header-actions [aria-label="Play in order"]')
      await vi.waitFor(() => expect(start()?.disabled).toBe(false))
      start()!.click()
      await vi.waitFor(() => expect(played).toEqual(['100']))
      mount.querySelector<HTMLButtonElement>('#toggle-playback-panel')!.click()
      const order = (selector: string) => Array.from(mount.querySelectorAll(selector), row => row.getAttribute('data-discovery-track'))
      const queued = () => order('#playback-context [data-discovery-track]')
      const original = albumTracks.map(track => track.id)
      await vi.waitFor(() => expect(queued()).toEqual(original))
      mount.querySelector<HTMLButtonElement>('#local-player [aria-label="Shuffle"]')!.click()
      await vi.waitFor(() => expect(queued()).not.toEqual(original))
      const forecast = queued()
      expect(forecast[0]).toBe('100')
      expect(played).toEqual(['100'])
      expect(order('#catalog-discovery [data-discovery-track]')).toEqual(original)
      const next = () => mount.querySelector<HTMLButtonElement>('#local-player [aria-label="Next track"]')
      await vi.waitFor(() => expect(next()?.disabled).toBe(false))
      next()!.click()
      await vi.waitFor(() => expect(played).toEqual(forecast.slice(0, 2)))
      expect(queued()).toEqual(forecast)
      await vi.waitFor(() => expect(mount.querySelector('#playback-context [aria-current="true"]')?.getAttribute('data-discovery-track')).toBe(forecast[1]))
    } finally {
      random.mockRestore()
    }
  })
})
