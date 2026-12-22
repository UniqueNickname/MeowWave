import { invoke } from '@tauri-apps/api/core'
import { describe, expect, it, onTestFinished, vi } from 'vitest'
import { nextTick } from 'vue'
import { enter, mount, openCatalogLibrary, openTrackMenu, recording, signIn } from './support/authHarness'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn(), isTauri: () => true }))

describe('refreshed workspace', () => {
  it('moves queue controls into the persistent player and import into settings', async () => {
    await signIn()
    await vi.waitFor(() => expect(mount.querySelector('#local-player #toggle-playback-panel')).not.toBeNull())
    expect(mount.querySelector('header #toggle-playback-panel')).toBeNull()
    expect(mount.querySelector('header #open-import')).toBeNull()
    const toggle = mount.querySelector<HTMLButtonElement>('#toggle-playback-panel')!
    expect(toggle.getAttribute('aria-expanded')).toBe('false')
    toggle.click()
    await nextTick()
    expect(toggle.getAttribute('aria-expanded')).toBe('true')
    toggle.click()
    await nextTick()
    expect(toggle.getAttribute('aria-expanded')).toBe('false')
    const settings = mount.querySelector<HTMLButtonElement>('#open-settings')!
    expect(settings.textContent?.trim()).toBe('')
    expect(settings.getAttribute('aria-label')).toBe('Settings')
    settings.click()
    await vi.waitFor(() => expect(mount.querySelector('main #open-import')).not.toBeNull())
    mount.querySelector<HTMLButtonElement>('main #open-import')!.click()
    await vi.waitFor(() => expect(location.hash).toBe('#/settings/transfer'))
    expect(mount.querySelector('#local-player')).not.toBeNull()
  })

  it('opens a recording directly and downloads through the existing native commands', async () => {
    const fallback = vi.mocked(invoke).getMockImplementation()!
    const track = recording.recording
    const audio = { title: track.title, state: 'playing', position_ms: 0, duration_ms: track.duration_ms, can_seek: true, volume: 0.6 }
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'catalog_page') return { items: [recording], next_cursor: null }
      if (command === 'audio_open_catalog_source' || command === 'audio_control') return audio
      if (command === 'download_status') return { recording_id: track.id, phase: 'ready', bytes: 42, error: null }
      return fallback(command, args)
    })
    await signIn()
    await openCatalogLibrary()
    const play = 'main [aria-label="Play Moonlit Signal"]'
    await vi.waitFor(() => expect(mount.querySelector(play)).not.toBeNull())
    mount.querySelector<HTMLButtonElement>(play)!.click()
    await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith('audio_open_catalog_source', { recordingId: track.id, searchUnregistered: true }))
    await vi.waitFor(() => expect(mount.querySelector('#local-player')?.textContent).toContain('Meadow Lines'))
    const download = 'main [aria-label="Download Moonlit Signal"]'
    await vi.waitFor(() => expect(mount.querySelector<HTMLButtonElement>(download)?.disabled).toBe(false))
    mount.querySelector<HTMLButtonElement>(download)!.click()
    await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith('download_start', { recordingId: track.id }))
  })
  it('pauses and resumes the same track from its list row without reopening audio', async () => {
    const fallback = vi.mocked(invoke).getMockImplementation()!
    const track = recording.recording
    let state = 'playing'
    const audio = () => ({ title: track.title, state, position_ms: 45000, duration_ms: track.duration_ms, can_seek: true, volume: 0.6 })
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'catalog_page') return { items: [recording], next_cursor: null }
      if (command === 'audio_open_catalog_source') {
        state = 'playing'
        return audio()
      }
      if (command === 'audio_control') {
        const { action } = args as { action: { kind: string } }
        if (action.kind === 'pause') state = 'paused'
        if (action.kind === 'play') state = 'playing'
        return audio()
      }
      return fallback(command, args)
    })
    await signIn()
    await openCatalogLibrary()
    const play = 'main [aria-label="Play Moonlit Signal"]'
    const pause = 'main [aria-label="Pause Moonlit Signal"]'
    await vi.waitFor(() => expect(mount.querySelector<HTMLButtonElement>(play)?.disabled).toBe(false))
    mount.querySelector<HTMLButtonElement>(play)!.click()
    await vi.waitFor(() => expect(mount.querySelector<HTMLButtonElement>(pause)?.disabled).toBe(false))
    mount.querySelector<HTMLButtonElement>(pause)!.click()
    await vi.waitFor(() => expect(mount.querySelector<HTMLButtonElement>(play)?.disabled).toBe(false))
    expect(invoke).toHaveBeenCalledWith('audio_control', { action: { kind: 'pause' } })
    mount.querySelector<HTMLButtonElement>(play)!.click()
    await vi.waitFor(() => expect(mount.querySelector<HTMLButtonElement>(pause)?.disabled).toBe(false))
    expect(invoke).toHaveBeenCalledWith('audio_control', { action: { kind: 'play' } })
    expect(vi.mocked(invoke).mock.calls.filter(([name]) => name === 'audio_open_catalog_source')).toHaveLength(1)
  })
  it('advances to the next queue item when playback ends and allows manual skip', async () => {
    const fallback = vi.mocked(invoke).getMockImplementation()!
    const second = { ...recording, recording: { ...recording.recording, id: 'second-recording', title: 'Second track' } }
    let current = recording.recording
    let ended = false
    const audio = () => ({ title: current.title, state: ended ? 'ended' : 'playing', position_ms: 0, duration_ms: current.duration_ms, can_seek: true, volume: 0.6 })
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'catalog_page') return { items: [recording, second], next_cursor: null }
      if (command === 'audio_open_catalog_source') {
        current = (args as { recordingId: string }).recordingId === second.recording.id ? second.recording : recording.recording
        ended = false
        return audio()
      }
      if (command === 'audio_control') return audio()
      return fallback(command, args)
    })
    await signIn()
    await openCatalogLibrary()
    for (const title of [recording.recording.title, second.recording.title]) {
      await openTrackMenu(title)
      const add = `main [aria-label="Add ${title} to queue"]`
      await vi.waitFor(() => expect(mount.querySelector(add)).not.toBeNull())
      mount.querySelector<HTMLButtonElement>(add)!.click()
    }
    const next = '#local-player [aria-label="Next track"]'
    await vi.waitFor(() => expect(mount.querySelector<HTMLButtonElement>(next)?.disabled).toBe(false))
    mount.querySelector<HTMLButtonElement>(next)!.click()
    await vi.waitFor(() => expect(mount.querySelector('#local-player')?.textContent).toContain(recording.recording.title))
    await vi.waitFor(() => expect(mount.querySelector<HTMLButtonElement>('#local-player [aria-label="Pause"]')?.disabled).toBe(false))
    ended = true
    await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith('audio_open_catalog_source', { recordingId: second.recording.id, searchUnregistered: true }), { timeout: 2000 })
    await vi.waitFor(() => expect(mount.querySelector('#local-player')?.textContent).toContain(second.recording.title))
  })
  it('shares the current recording like between the player and catalog across navigation', async () => {
    const connectivity = vi.spyOn(navigator, 'onLine', 'get').mockReturnValue(false)
    onTestFinished(() => { connectivity.mockRestore() })
    const fallback = vi.mocked(invoke).getMockImplementation()!
    const track = recording.recording
    let liked = false
    const audio = { title: track.title, state: 'playing', position_ms: 0, duration_ms: track.duration_ms, can_seek: true, volume: 0.6 }
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'catalog_page') return {
        items: [{ ...recording, recording: { ...track, like: { active: liked, pending: false, conflict: false } } }],
        next_cursor: null,
      }
      if (command === 'audio_open_catalog_source' || command === 'audio_control') return audio
      if (command === 'set_liked') {
        liked = (args as { active: boolean }).active
        return null
      }
      return fallback(command, args)
    })
    await signIn()
    await openCatalogLibrary()
    const play = 'main [aria-label="Play Moonlit Signal"]'
    const catalogLike = 'main [aria-label="Like Moonlit Signal"]'
    await vi.waitFor(() => expect(mount.querySelector(play)).not.toBeNull())
    mount.querySelector<HTMLButtonElement>(play)!.click()
    await vi.waitFor(() => expect(mount.querySelector('#player-like')).not.toBeNull())
    mount.querySelector<HTMLButtonElement>('#player-like')!.click()
    await vi.waitFor(() => expect(mount.querySelector(catalogLike)?.getAttribute('aria-pressed')).toBe('true'))
    mount.querySelector<HTMLButtonElement>('#open-settings')!.click()
    await nextTick()
    expect(mount.querySelector('#player-like')?.getAttribute('aria-pressed')).toBe('true')
    mount.querySelector<HTMLButtonElement>('#player-like')!.click()
    await vi.waitFor(() => expect(mount.querySelector('#player-like')?.getAttribute('aria-pressed')).toBe('false'))
    expect(invoke).toHaveBeenCalledWith('set_liked', expect.objectContaining({ recordingId: track.id, active: false }))
  })
  it('shows saved albums in the library and filters and opens them directly', async () => {
    const fallback = vi.mocked(invoke).getMockImplementation()!
    const release = { kind: 'release', release: { id: 'album-1', title: 'Moon Album', artists: recording.recording.artists, type: 'album', group_id: 'group-1' } }
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'catalog_page') {
        const view = (args as { view: { kind: string } }).view
        return { items: view.kind === 'saved_albums' ? [release] : [recording], next_cursor: null }
      }
      return fallback(command, args)
    })
    await signIn()
    mount.querySelector<HTMLButtonElement>('#toggle-media-library')!.click()
    await nextTick()
    const album = '#media-library [title="Moon Album"]'
    await vi.waitFor(() => expect(mount.querySelector(album)).not.toBeNull())
    expect(mount.querySelector('#library-albums')).not.toBeNull()
    const albumButtons = Array.from(mount.querySelectorAll('#library-content button'))
    expect(albumButtons.some(button => button.textContent?.trim() === 'Albums')).toBe(false)
    mount.querySelector<HTMLButtonElement>('#toggle-library-search')!.click()
    await nextTick()
    enter('#library-search', 'no match')
    await vi.waitFor(() => expect(mount.querySelector(album)).toBeNull())
    expect(mount.querySelector('#library-albums')).toBeNull()
    enter('#library-search', 'Meadow')
    await vi.waitFor(() => expect(mount.querySelector(album)).not.toBeNull())
    mount.querySelector<HTMLButtonElement>('#open-settings')!.click()
    await nextTick()
    mount.querySelector<HTMLButtonElement>(album)!.click()
    await vi.waitFor(() => expect(mount.querySelector('#workspace-heading')?.textContent?.trim()).toBe('Moon Album'))
    expect(invoke).toHaveBeenCalledWith('catalog_page', { view: { kind: 'release', id: release.release.id }, cursor: null, requestId: expect.any(String) })
    mount.querySelector<HTMLButtonElement>('#open-library')!.click()
    await vi.waitFor(() => expect(mount.querySelector('#library-albums-card button')).not.toBeNull())
    mount.querySelector<HTMLButtonElement>('#library-albums-card button')!.click()
    await vi.waitFor(() => expect(location.hash).toBe('#/library/albums'))
    await vi.waitFor(() => expect(mount.querySelector('main')?.textContent).toContain('Moon Album'))
  })
  it('follows artists, searches only library cards and keeps them in the compact rail', async () => {
    const fallback = vi.mocked(invoke).getMockImplementation()!
    const artist = { id: 'artist-1', name: 'Meadow Lines', discovery_id: '123', artwork: null }
    let followed = true
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'followed_artists') return followed ? [artist] : []
      if (command === 'followed_artist_state') return { active: followed, pending: false, conflict: false }
      if (command === 'set_followed_artist') {
        followed = (args as { active: boolean }).active
        return { active: followed, pending: true, conflict: false }
      }
      if (command === 'catalog_discovery') return {
        artists: [{ id: '123', name: artist.name, artwork: null }],
        albums: [], tracks: [], partial: false, next_offset: null,
      }
      return fallback(command, args)
    })
    await signIn()
    mount.querySelector<HTMLButtonElement>('#toggle-media-library')!.click()
    await nextTick()
    const card = '#media-library [title="Meadow Lines"]'
    await vi.waitFor(() => expect(mount.querySelector(card)).not.toBeNull())
    mount.querySelector<HTMLButtonElement>('#toggle-library-search')!.click()
    await nextTick()
    const search = mount.querySelector('#library-search')!
    const liked = mount.querySelector('#library-liked-tracks')!
    expect(search.compareDocumentPosition(liked) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy()
    vi.mocked(invoke).mockClear()
    enter('#library-search', 'unknown')
    await vi.waitFor(() => expect(mount.querySelector(card)).toBeNull())
    expect(invoke).not.toHaveBeenCalledWith('catalog_page', expect.objectContaining({ view: expect.objectContaining({ kind: 'search' }) }))
    expect(invoke).not.toHaveBeenCalledWith('catalog_discovery', expect.anything())
    enter('#library-search', 'meadow')
    await vi.waitFor(() => expect(mount.querySelector(card)).not.toBeNull())
    mount.querySelector<HTMLButtonElement>('#toggle-media-library')!.click()
    await nextTick()
    expect(mount.querySelector('#library-search')).toBeNull()
    mount.querySelector<HTMLButtonElement>(card)!.click()
    await vi.waitFor(() => expect(mount.querySelector('#artist-follow')?.getAttribute('aria-pressed')).toBe('true'))
    mount.querySelector<HTMLButtonElement>('#artist-follow')!.click()
    await vi.waitFor(() => expect(mount.querySelector(card)).toBeNull())
    expect(invoke).toHaveBeenCalledWith('set_followed_artist', expect.objectContaining({ artistId: '123', discovery: true, active: false }))
    mount.querySelector<HTMLButtonElement>('#artist-follow')!.click()
    await vi.waitFor(() => expect(mount.querySelector(card)).not.toBeNull())
  })
})
