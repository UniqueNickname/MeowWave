import type { DiscoveryResult, DiscoveryTrack } from '../src/shared/platform'
import { invoke } from '@tauri-apps/api/core'
import { describe, expect, it, vi } from 'vitest'
import { enter, mount, openCatalogLibrary, openTrackMenu, recording, signIn, submit } from './support/authHarness'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn(), isTauri: () => true }))

const artist = { id: '123', name: 'Example Band', artwork: null, release_count: 19 }
const cover = 'https://cdn-images.dzcdn.net/images/cover/abc/250x250.jpg'
const thumbnail = 'data:image/jpeg;base64,/9j/'
const album = { id: '456', title: 'Example Album', artist, artwork: cover, release_date: '2021-03-19', release_type: 'album' }
const track: DiscoveryTrack = { id: '789', title: 'Example Song', artist, album, duration_ms: 180000, explicit: false }
const catalog: DiscoveryResult = { artists: [artist], albums: [album], tracks: [track], partial: false, next_offset: null }
const audio = { title: track.title, state: 'playing', position_ms: 0, duration_ms: 180000, can_seek: true, volume: 0.6 }

async function search() {
  await signIn()
  enter('#catalog-query', artist.name)
  submit('#catalog-search')
  await vi.waitFor(() => expect(mount.querySelector('#catalog-discovery')?.textContent).toContain(track.title))
}

describe('metadata-first discovery', () => {
  it('updates the album download button without inline progress using local files, not queued tracks', async () => {
    const second = { ...track, id: '790', title: 'Second album song' }
    const fallback = vi.mocked(invoke).getMockImplementation()!
    let saved = 0
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'catalog_discovery') return { ...catalog, tracks: [track, second] }
      if (command === 'download_list') return [track, second].slice(0, saved).map(item => ({
        recording_id: item.id, title: item.title, size_bytes: 4096, duration_ms: item.duration_ms,
        discovery_track_id: item.id,
      }))
      if (command === 'download_queue') return [{
        operation_id: 'pending', discovery_id: second.id, phase: 'queued', error: null,
      }]
      return fallback(command, args)
    })
    await search()
    mount.querySelector<HTMLButtonElement>('#catalog-discovery button:has([title="Example Album"])')!.click()
    await vi.waitFor(() => expect(mount.querySelector('#workspace-heading')?.textContent?.trim()).toBe(album.title))
    const actions = () => mount.querySelector('#collection-header-actions [data-collection-actions]')
    const progress = () => actions()?.querySelector('button[title="Downloaded 1/2"], button[title="Album fully downloaded"]')?.getAttribute('title')
    expect(progress()).toBeUndefined()
    saved = 1
    await vi.waitFor(() => expect(progress()).toBe('Downloaded 1/2'), { timeout: 3500 })
    expect(actions()?.textContent).not.toContain('Downloaded 1/2')
    saved = 2
    await vi.waitFor(() => expect(progress()).toBe('Album fully downloaded'), { timeout: 3500 })
    expect(actions()?.textContent).not.toContain('Album fully downloaded')
    saved = 0
    await vi.waitFor(() => expect(progress()).toBeUndefined(), { timeout: 3500 })
  }, 12000)

  it('shows the entire album in Downloads before the first source search finishes', async () => {
    const second = { ...track, id: '790', title: 'Second queued song' }
    const activeId = 'active-album-recording'
    let transferring = false
    const fallback = vi.mocked(invoke).getMockImplementation()!
    let finishSearch!: (tracks: unknown[]) => void
    const firstSearch = new Promise<unknown[]>((resolve) => { finishSearch = resolve })
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'catalog_discovery') return { ...catalog, tracks: [track, second] }
      if (command === 'search_music') {
        const { provider, query } = args as { provider: string; query: string }
        if (provider === 'soundcloud' && query.endsWith(track.title)) return firstSearch
        if (provider === 'soundcloud') return [{ provider, external_id: '102', title: second.title, channel: artist.name, duration_ms: second.duration_ms }]
        return []
      }
      if (command === 'check_music_source') return true
      if (command === 'request_external_action') {
        if ((args as { externalId: string }).externalId === '101') transferring = true
        return null
      }
      if (command === 'download_list') return []
      if (command === 'download_status' && transferring) {
        return { recording_id: activeId, phase: 'downloading', bytes: 1048576, error: null }
      }
      if (command === 'download_queue') return transferring ? [{
        operation_id: 'active-album-job', recording_id: activeId, title: track.title,
        phase: 'queued', error: null, source_key: 'external:soundcloud:101', discovery_id: track.id,
      }] : []
      return fallback(command, args)
    })
    await search()
    mount.querySelector<HTMLButtonElement>('#catalog-discovery button:has([title="Example Album"])')!.click()
    const button = () => mount.querySelector<HTMLButtonElement>('#collection-header-actions [aria-label="Download Example Album"]')
    await vi.waitFor(() => expect(button()?.disabled).toBe(false))
    button()!.click()
    try {
      await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith('search_music', { provider: 'soundcloud', operation: 'download', query: `${artist.name} ${track.title}`, expectedTitles: [track.title] }))
      mount.querySelector<HTMLButtonElement>('#open-downloads')!.click()
      await vi.waitFor(() => {
        const panel = mount.querySelector('#downloads-panel')?.textContent
        expect(panel).toContain(track.title)
        expect(panel).toContain('Resolving source')
        expect(panel).toContain(second.title)
        expect(panel).toContain('Waiting to download')
      })
    } finally {
      finishSearch([{ provider: 'soundcloud', external_id: '101', title: track.title, channel: artist.name, duration_ms: track.duration_ms }])
    }
    await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith('request_external_action',
      expect.objectContaining({ externalId: '102', action: 'download' })))
    await vi.waitFor(() => {
      const progress = mount.querySelector('#downloads-panel [role="status"]')?.textContent
      expect(progress).toContain(track.title)
      expect(progress).toContain('1.0')
    }, { timeout: 3500 })
  })

  it('renders the catalog without probing audio, then tries compatible sources on demand', async () => {
    const fallback = vi.mocked(invoke).getMockImplementation()!
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'catalog_discovery') return catalog
      if (command === 'discovery_artwork') return thumbnail
      if (command === 'music_source_settings') return { policy: { playback: {}, download: { soundcloud: { enabled: true, priority: 0 } } } }
      if (command === 'search_music') {
        const { provider } = args as { provider: string }
        if (provider === 'soundcloud') return [
          { provider, external_id: '100', title: 'Example Song (Live)', channel: artist.name, duration_ms: 180000 },
          { provider, external_id: '101', title: track.title, channel: artist.name, duration_ms: 180000 },
        ]
        if (provider === 'youtube_music') return [{ provider: 'youtube', external_id: 'abcdefghijk', title: track.title, channel: artist.name, duration_ms: 180000 }]
        return []
      }
      if (command === 'audio_open_external') {
        if ((args as { externalId: string }).externalId === '101') throw new Error('EXTERNAL_AUDIO_UNAVAILABLE')
        return audio
      }
      if (command === 'audio_control') return audio
      if (command === 'request_external_action') return null
      return fallback(command, args)
    })
    await search()
    expect(mount.querySelector('#catalog-discovery')?.textContent).toContain(album.title)
    await vi.waitFor(() => expect(mount.querySelector('#catalog-discovery img')?.getAttribute('src')).toBe(thumbnail))
    expect(invoke).not.toHaveBeenCalledWith('search_music', expect.anything())
    expect(invoke).not.toHaveBeenCalledWith('check_music_source', expect.anything())
    await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith('metadata_search', expect.objectContaining({ query: artist.name })))
    await vi.waitFor(() => expect(mount.querySelector<HTMLButtonElement>('#catalog-discovery [aria-label="Play Example Song"]')?.disabled).toBe(false))
    mount.querySelector<HTMLButtonElement>('#catalog-discovery [aria-label="Play Example Song"]')!.click()
    await vi.waitFor(() => expect(mount.querySelector('#local-player')?.textContent).toContain(track.title))
    await vi.waitFor(() => expect(mount.querySelector<HTMLButtonElement>('#local-player [aria-label="Pause"]')?.disabled).toBe(false))
    expect(mount.querySelector('#local-player img')?.getAttribute('src')).toBe(thumbnail)
    expect(vi.mocked(invoke).mock.calls.filter(([command]) => command === 'audio_open_external').map(([, args]) => (args as { externalId: string }).externalId)).toEqual(['101', 'abcdefghijk'])
    expect(vi.mocked(invoke).mock.calls.filter(([command]) => command === 'search_music').map(([, args]) => (args as { provider: string }).provider)).toEqual(['soundcloud', 'hitmos_fm', 'youtube_music'])
    await vi.waitFor(() => expect(mount.querySelector<HTMLButtonElement>('#player-like')?.disabled).toBe(false))
    mount.querySelector<HTMLButtonElement>('#player-like')!.click()
    await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith('request_external_action', expect.objectContaining({ provider: 'youtube', externalId: 'abcdefghijk', action: 'like' })))
    await vi.waitFor(() => expect(mount.querySelector('#player-like')?.getAttribute('aria-pressed')).toBe('true'))
    await vi.waitFor(() => expect(mount.querySelector<HTMLButtonElement>('#player-download')?.disabled).toBe(false))
    mount.querySelector<HTMLButtonElement>('#player-download')!.click()
    await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith('request_external_action', expect.objectContaining({
      provider: 'soundcloud', externalId: '101', action: 'download', metadata: expect.objectContaining({ album: album.title }),
    })))
  })

  it('queues a download with the matched discovery metadata and cover', async () => {
    const fallback = vi.mocked(invoke).getMockImplementation()!
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'catalog_discovery') return catalog
      if (command === 'discovery_artwork') return thumbnail
      if (command === 'search_music') return [{ provider: 'soundcloud', external_id: '101', title: track.title, channel: artist.name, duration_ms: 180000 }]
      if (command === 'check_music_source') return true
      if (command === 'request_external_action') return null
      return fallback(command, args)
    })
    await search()
    await vi.waitFor(() => expect(mount.querySelector('#catalog-discovery img')?.getAttribute('src')).toBe(thumbnail))
    const button = '#catalog-discovery [aria-label="Download Example Song"]'
    await vi.waitFor(() => expect(mount.querySelector<HTMLButtonElement>(button)?.disabled).toBe(false))
    mount.querySelector<HTMLButtonElement>(button)!.click()
    await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith('request_external_action', {
      provider: 'soundcloud',
      externalId: '101',
      title: track.title,
      durationMs: track.duration_ms,
      action: 'download',
      metadata: {
        title: track.title,
        artist: artist.name,
        discovery_id: track.id,
        artist_id: artist.id,
        album_id: album.id,
        album: album.title,
        artwork_url: cover,
        artist_artwork_url: artist.artwork,
      },
    }))
  })

  it('queues known tracks from a partial album and uses a different source after a transfer fails', async () => {
    const fallback = vi.mocked(invoke).getMockImplementation()!
    const bad = { provider: 'soundcloud', external_id: '101', title: track.title, channel: artist.name, duration_ms: track.duration_ms }
    const good = { ...bad, provider: 'youtube', external_id: 'abcdefghijk' }
    let queued = false
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'catalog_discovery') {
        return (args as { request: { scope: string } }).request.scope === 'release'
          ? { ...catalog, partial: true }
          : catalog
      }
      if (command === 'search_music') {
        const { provider } = args as { provider: string }
        return provider === 'soundcloud' ? [bad] : provider === 'youtube_music' ? [good] : []
      }
      if (command === 'check_music_source') return true
      if (command === 'discovery_source_hint' && queued) return bad
      if (command === 'request_external_action') {
        queued = true
        return null
      }
      if (command === 'download_queue') return queued ? [{
        operation_id: 'failed-operation', recording_id: 'failed-recording', title: track.title,
        phase: 'retry', error: 'EXTERNAL_AUDIO_UNAVAILABLE', source_key: 'external:soundcloud:101', discovery_id: track.id,
      }] : []
      return fallback(command, args)
    })
    await search()
    mount.querySelector<HTMLButtonElement>('#catalog-discovery button:has([title="Example Album"])')!.click()
    const button = () => mount.querySelector<HTMLButtonElement>(`#collection-header-actions [aria-label="Download ${album.title}"]`)
    await vi.waitFor(() => expect(button()?.disabled).toBe(false))
    button()!.click()
    await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith('request_external_action',
      expect.objectContaining({ externalId: '101', action: 'download' })))
    await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith('request_external_action',
      expect.objectContaining({ externalId: 'abcdefghijk', action: 'download' })), { timeout: 3500 })
    expect(vi.mocked(invoke).mock.calls.filter(([command]) => command === 'request_external_action')).toHaveLength(2)
  })

  it('switches the open search row from queued to downloaded and confirms removal', async () => {
    const fallback = vi.mocked(invoke).getMockImplementation()!
    let completed = false
    const recordingId = 'downloaded-recording'
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'catalog_discovery') return catalog
      if (command === 'download_queue') return completed ? [] : [{
        operation_id: 'download-operation', recording_id: recordingId, title: track.title,
        phase: 'queued', error: null, discovery_id: track.id, source_key: 'external:soundcloud:101',
      }]
      if (command === 'download_list') return completed ? [{
        recording_id: recordingId, title: track.title, artist: artist.name,
        album: album.title, duration_ms: track.duration_ms, size_bytes: 4096,
        identity_keys: [`discovery:${track.id}`, 'external:soundcloud:101'],
      }] : []
      return fallback(command, args)
    })
    await search()
    const row = `[data-discovery-track="${track.id}"]`
    await vi.waitFor(() => expect(mount.querySelector(`${row} [aria-label="Downloading Example Song"]`)).not.toBeNull(), { timeout: 3500 })
    completed = true
    const check = `${row} [aria-label="Example Song downloaded"]`
    await vi.waitFor(() => expect(mount.querySelector<HTMLButtonElement>(check)?.disabled).toBe(false), { timeout: 3500 })
    expect(mount.querySelector(`${row} [aria-label="Download Example Song"]`)).toBeNull()
    expect(mount.querySelector(`${row} [role="status"]`)).toBeNull()
    mount.querySelector<HTMLButtonElement>(check)!.click()
    await vi.waitFor(() => expect(mount.querySelector('#remove-download-title')).not.toBeNull())
    expect(mount.querySelector('#remove-download-description')?.textContent).toContain(track.title)
    expect(invoke).not.toHaveBeenCalledWith('request_external_action', expect.anything())
  }, 10000)

  it('allows downloading again after a queued error', async () => {
    const fallback = vi.mocked(invoke).getMockImplementation()!
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'catalog_discovery') return catalog
      if (command === 'download_queue') return [{
        operation_id: 'download-operation', recording_id: 'retry-recording', title: track.title,
        phase: 'retry', error: 'EXTERNAL_AUDIO_UNAVAILABLE', discovery_id: track.id,
        source_key: 'external:soundcloud:101',
      }]
      if (command === 'download_list') return []
      return fallback(command, args)
    })
    await search()
    const row = `[data-discovery-track="${track.id}"]`
    await vi.waitFor(() => expect(mount.querySelector<HTMLButtonElement>(`${row} [aria-label="Download Example Song"]`)?.disabled).toBe(false))
    expect(mount.querySelector(`${row} [aria-label="Downloading Example Song"]`)).toBeNull()
  })

  it('navigates to external artist and album pages without using their IDs as canonical UUIDs', async () => {
    const fallback = vi.mocked(invoke).getMockImplementation()!
    const artistArtwork = 'https://cdn-images.dzcdn.net/images/artist/abc/500x500.jpg'
    const withArtwork = { ...artist, artwork: artistArtwork }
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'catalog_discovery') {
        const { request } = args as { request: { scope?: string } }
        if (request.scope === 'release') return { ...catalog, artists: [] }
        return { ...catalog, artists: [withArtwork] }
      }
      if (command === 'discovery_artwork') return thumbnail
      return fallback(command, args)
    })
    await search()
    mount.querySelector<HTMLButtonElement>('#catalog-discovery button:has([title="Example Band"])')!.click()
    await vi.waitFor(() => expect(mount.querySelector('#workspace-heading')?.textContent?.trim()).toBe(artist.name))
    await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith('catalog_discovery', { request: { scope: 'artist', id: artist.id, offset: 0 }, requestId: expect.any(String) }))
    await vi.waitFor(() => expect(mount.querySelector('#workspace-heading')?.parentElement?.textContent).toContain('Releases: 19'))
    expect(mount.querySelector('#workspace-heading')?.parentElement?.textContent).not.toContain('fans')
    const headerImage = () => mount.querySelector('#workspace-heading')?.closest('header')?.querySelector('img')?.getAttribute('src')
    await vi.waitFor(() => expect(headerImage()).toBe(thumbnail))
    await vi.waitFor(() => expect(mount.querySelector('#catalog-discovery button:has([title="Example Album"])')).not.toBeNull())
    mount.querySelector<HTMLButtonElement>('#catalog-discovery button:has([title="Example Album"])')!.click()
    await vi.waitFor(() => expect(mount.querySelector('#workspace-heading')?.textContent?.trim()).toBe(album.title))
    await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith('catalog_discovery', { request: { scope: 'release', id: album.id, offset: 0 }, requestId: expect.any(String) }))
    await vi.waitFor(() => expect(mount.querySelector('#workspace-heading')?.parentElement?.textContent).toContain('2021'))
    expect(mount.querySelector('#collection-header-actions [aria-label="Play in order"]')).not.toBeNull()
    expect(mount.querySelector('#collection-header-actions [aria-label="Shuffle play"]')).not.toBeNull()
    expect(mount.querySelector('#collection-header-actions [aria-label="Download Example Album"]')).not.toBeNull()
    expect(invoke).not.toHaveBeenCalledWith('catalog_page', expect.objectContaining({ view: expect.objectContaining({ id: artist.id }) }))
    expect(invoke).not.toHaveBeenCalledWith('catalog_page', expect.objectContaining({ view: expect.objectContaining({ id: album.id }) }))
    expect(invoke).not.toHaveBeenCalledWith('search_music', expect.anything())
    mount.querySelector<HTMLButtonElement>('header [aria-label="Back"]')!.click()
    await vi.waitFor(() => expect(mount.querySelector('#workspace-heading')?.textContent?.trim()).toBe(artist.name))
    expect(headerImage()).toBe(thumbnail)
    mount.querySelector<HTMLButtonElement>('header [aria-label="Forward"]')!.click()
    await vi.waitFor(() => expect(mount.querySelector('#workspace-heading')?.textContent?.trim()).toBe(album.title))
    await vi.waitFor(() => expect(mount.querySelector('main header [data-album-artist]')).not.toBeNull())
    const headerArtist = mount.querySelector<HTMLButtonElement>('main header [data-album-artist]')!
    expect(headerArtist.textContent?.trim()).toBe(artist.name)
    vi.mocked(invoke).mockClear()
    headerArtist.click()
    await vi.waitFor(() => expect(mount.querySelector('#workspace-heading')?.textContent?.trim()).toBe(artist.name))
    await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith('catalog_discovery', { request: { scope: 'artist', id: artist.id, offset: 0 }, requestId: expect.any(String) }))
  })

  it('likes an external album, opens it from the library and removes it again', async () => {
    const fallback = vi.mocked(invoke).getMockImplementation()!
    let saved = false
    const release = {
      id: 'release-uuid', group_id: 'group-uuid', title: album.title,
      artists: [artist], type: 'album', discovery_id: album.id, discovery_artwork: cover,
    }
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'catalog_discovery') return catalog
      if (command === 'discovery_artwork') return thumbnail
      if (command === 'discovery_album_state') return { active: saved, pending: false, conflict: false }
      if (command === 'set_discovery_album') {
        saved = (args as { active: boolean }).active
        return { active: saved, pending: true, conflict: false }
      }
      if (command === 'catalog_page' && (args as { view: { kind: string } }).view.kind === 'saved_albums') {
        return { items: saved ? [{ kind: 'release', release }] : [], next_cursor: null }
      }
      return fallback(command, args)
    })
    await search()
    mount.querySelector<HTMLButtonElement>('#catalog-discovery button:has([title="Example Album"])')!.click()
    const heart = () => mount.querySelector<HTMLButtonElement>('#album-like')
    const card = '#media-library [title="Example Album"]'
    await vi.waitFor(() => expect(heart()?.getAttribute('aria-pressed')).toBe('false'))
    const actions = heart()!.closest('[data-collection-actions]')!
    const controls = actions.querySelectorAll('button').length
    heart()!.click()
    await vi.waitFor(() => expect(heart()?.getAttribute('aria-pressed')).toBe('true'))
    expect(actions.querySelectorAll('button')).toHaveLength(controls)
    expect(actions.querySelector('[role="status"], [role="alert"]')).toBeNull()
    expect(invoke).toHaveBeenCalledWith('set_discovery_album', expect.objectContaining({ albumId: album.id, active: true }))
    await vi.waitFor(() => expect(mount.querySelector(card)).not.toBeNull())
    mount.querySelector<HTMLButtonElement>('#open-settings')!.click()
    await vi.waitFor(() => expect(mount.querySelector('#album-like')).toBeNull())
    mount.querySelector<HTMLButtonElement>(card)!.click()
    await vi.waitFor(() => expect(heart()?.getAttribute('aria-pressed')).toBe('true'))
    expect(mount.querySelector('#catalog-discovery')?.textContent).toContain(track.title)
    heart()!.click()
    await vi.waitFor(() => expect(mount.querySelector(card)).toBeNull())
    expect(invoke).toHaveBeenCalledWith('set_discovery_album', expect.objectContaining({ albumId: album.id, active: false }))
    expect(invoke).not.toHaveBeenCalledWith('set_liked', expect.anything())
  })

  it('defaults to filtered discography and preserves the expandable five of ten popular tracks', async () => {
    const fallback = vi.mocked(invoke).getMockImplementation()!
    const single = { ...album, id: '457', title: 'Example Single', release_type: 'single', release_date: '2025-01-01' }
    const ep = { ...album, id: '458', title: 'Example EP', release_type: 'ep', release_date: '2024-01-01' }
    const songs = Array.from({ length: 12 }, (_, index) => ({ ...track, id: String(800 + index), title: `Popular ${index + 1}` }))
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'catalog_discovery') {
        const { request } = args as { request: { scope?: string } }
        if (request.scope === 'artist') return { ...catalog, albums: [album, ep, single], tracks: songs }
        return catalog
      }
      return fallback(command, args)
    })
    await search()
    mount.querySelector<HTMLButtonElement>('#catalog-discovery button:has([title="Example Band"])')!.click()
    await vi.waitFor(() => expect(mount.querySelectorAll('#catalog-discovery [data-discovery-track]')).toHaveLength(5))
    const page = mount.querySelector('#catalog-discovery')!
    expect(page.querySelector('#artist-discography-tab')?.getAttribute('aria-selected')).toBe('true')
    expect(page.querySelector('#artist-popular-panel')?.getAttribute('style')).toContain('display: none')
    expect(page.querySelector('[data-discography-grid]')?.textContent).toContain('Example Single')
    page.querySelector<HTMLButtonElement>('[data-discography-filter="artistSingles"]')!.click()
    await vi.waitFor(() => expect(page.querySelectorAll('[data-discography-grid] [data-release-group]')).toHaveLength(2))
    expect(page.querySelector('[data-discography-grid]')?.textContent).not.toContain(album.title)
    page.querySelector<HTMLButtonElement>('#artist-popular-tab')!.click()
    await vi.waitFor(() => expect(page.querySelector('#artist-popular-tab')?.getAttribute('aria-selected')).toBe('true'))
    const headerActions = mount.querySelector('#artist-header-actions')!
    expect(headerActions.querySelector('[aria-label="Play in order"]')).not.toBeNull()
    expect(headerActions.querySelector('[aria-label="Shuffle play"]')).not.toBeNull()
    expect(headerActions.querySelector('#artist-follow')).not.toBeNull()
    expect(page.querySelector('[data-collection-actions]')).toBeNull()
    expect(page.querySelector('[aria-label="Download Example Album"]')).toBeNull()
    expect(page.querySelector('[aria-label="Download Example Single"]')).toBeNull()
    expect(page.querySelectorAll('[data-release-group="artistSingles"] button:not([aria-label])')).toHaveLength(2)
    expect(page.querySelector('[data-release-group="artistSingles"] button[aria-label="Play Example Single"]')).not.toBeNull()
    expect(page.querySelector('[data-release-group="artistSingles"] button[aria-label="Play Example EP"]')).not.toBeNull()
    const toggle = page.querySelector<HTMLButtonElement>('#artist-popular-toggle')!
    toggle.click()
    await vi.waitFor(() => expect(page.querySelectorAll('[data-discovery-track]')).toHaveLength(10))
    expect(page.textContent).not.toContain('Popular 11')
    toggle.click()
    await vi.waitFor(() => expect(page.querySelectorAll('[data-discovery-track]')).toHaveLength(5))
  })

  it('expands credited artists in the track menu and opens the selected artist', async () => {
    const fallback = vi.mocked(invoke).getMockImplementation()!
    const second = { id: '124', name: 'Guest Artist', artwork: null }
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'catalog_discovery') {
        const { request } = args as { request: { scope?: string; id?: string } }
        if (request.scope === 'recording' && request.id === track.id) return { ...catalog, artists: [artist, second] }
        return catalog
      }
      return fallback(command, args)
    })
    await search()
    await vi.waitFor(() => expect(mount.querySelector('[data-discovery-track="789"]')?.textContent).toContain('Example Band, Guest Artist'))
    mount.querySelector<HTMLButtonElement>('#catalog-discovery [aria-label="More actions for Example Song"]')!.click()
    await vi.waitFor(() => expect(mount.querySelector('dialog [role="menuitem"][aria-expanded="false"]')).not.toBeNull())
    const menu = mount.querySelector('dialog [role="menu"]')!
    expect(menu.textContent).not.toContain('Radio')
    expect(menu.textContent).not.toContain('Download by link')
    menu.querySelector<HTMLButtonElement>('[aria-expanded="false"]')!.click()
    const guest = () => Array.from(menu.querySelectorAll<HTMLButtonElement>('button')).find(button => button.textContent?.trim() === second.name)
    await vi.waitFor(() => expect(guest()).toBeDefined())
    guest()!.click()
    await vi.waitFor(() => expect(mount.querySelector('#workspace-heading')?.textContent?.trim()).toBe(second.name))
    expect(invoke).toHaveBeenCalledWith('catalog_discovery', { request: { scope: 'artist', id: second.id, offset: 0 }, requestId: expect.any(String) })
  })

  it('uses the saved discovery identity for incomplete downloaded catalog rows and player navigation', async () => {
    const fallback = vi.mocked(invoke).getMockImplementation()!
    const local = { ...recording.recording, title: track.title, artists: [], duration_ms: undefined }
    const saved = {
      recording_id: local.id, title: track.title, artist: artist.name, album: album.title,
      size_bytes: 4096, duration_ms: track.duration_ms, discovery_track_id: track.id,
      identity_keys: [`discovery:${track.id}`],
    }
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'catalog_page') return { items: [{ kind: 'recording', recording: local }], next_cursor: null }
      if (command === 'download_list') return [saved]
      if (command === 'catalog_metadata') return { [local.id]: local }
      if (command === 'player_recording') return local
      if (command === 'catalog_discovery') return catalog
      if (command === 'audio_open_managed' || command === 'audio_control') return audio
      return fallback(command, args)
    })
    await signIn()
    await openCatalogLibrary()
    await vi.waitFor(() => {
      expect(mount.querySelector('main')?.textContent).toContain(artist.name)
      expect(mount.querySelector('main')?.textContent).toContain(album.title)
      expect(mount.querySelector('main')?.textContent).toContain('3:00')
    })
    await openTrackMenu(track.title)
    const albumButton = () => Array.from(mount.querySelectorAll<HTMLButtonElement>('dialog [role="menuitem"]')).find(button => button.textContent?.trim() === 'Go to album')
    await vi.waitFor(() => expect(albumButton()).toBeDefined())
    albumButton()!.click()
    await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith('catalog_discovery', { request: { scope: 'release', id: album.id, offset: 0 }, requestId: expect.any(String) }))
    mount.querySelector<HTMLButtonElement>('[aria-label="Home"]')!.click()
    const play = `main section[aria-label="Downloaded tracks"] button[aria-label="Play ${track.title}"]`
    await vi.waitFor(() => {
      expect(mount.querySelector('#workspace-heading')?.textContent?.trim()).toMatch(/^Good (morning|afternoon|evening|night), Listener$/)
    })
    await openCatalogLibrary()
    await vi.waitFor(() => expect(mount.querySelector<HTMLButtonElement>(play)?.disabled).toBe(false))
    mount.querySelector<HTMLButtonElement>(play)!.click()
    const artistButton = `#local-player button[title="${artist.name}"]`
    await vi.waitFor(() => expect(mount.querySelector(artistButton)).not.toBeNull())
    mount.querySelector<HTMLButtonElement>(artistButton)!.click()
    await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith('catalog_discovery', { request: { scope: 'artist', id: artist.id, offset: 0 }, requestId: expect.any(String) }))
    expect(vi.mocked(invoke).mock.calls.filter(([name, args]) =>
      name === 'catalog_discovery' && (args as { request?: { q?: string } })?.request?.q)).toHaveLength(0)
  })

  it('does not offer raw audio search or extra pages when the catalog has tracks', async () => {
    const fallback = vi.mocked(invoke).getMockImplementation()!
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'catalog_discovery') return { ...catalog, partial: true, next_offset: 80 }
      return fallback(command, args)
    })
    await search()
    expect(mount.querySelector('#search-audio-files')).toBeNull()
    expect(mount.querySelector('#discovery-more')).toBeNull()
    expect(invoke).not.toHaveBeenCalledWith('search_music', expect.anything())
    expect(mount.querySelector('main')?.textContent).not.toContain('Some catalog results are unavailable.')
    expect(mount.querySelector('#catalog-discovery')?.textContent).toContain(track.title)
  })
})
