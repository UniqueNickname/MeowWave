import { invoke } from '@tauri-apps/api/core'
import { describe, expect, it, onTestFinished, vi } from 'vitest'
import { nextTick } from 'vue'
import { android, enter, mount, mountApp, openCatalogLibrary, openQueueAction, openTrackMenu, recording, signIn, submit, unmountApp, user } from './support/authHarness'

vi.mock('@tauri-apps/api/core', () => ({ invoke: vi.fn(), isTauri: () => true }))

describe('catalog and playback', () => {
  it('opens a downloaded local file, controls native playback and keeps it across pages', async () => {
    const defaultInvoke = vi.mocked(invoke).getMockImplementation()!
    let nativeTrack = { title: 'Local test.wav', state: 'paused', position_ms: 0, duration_ms: 9000, can_seek: true, volume: 0.6 }
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'download_list') return [{ recording_id: recording.recording.id, title: nativeTrack.title, size_bytes: 4096, duration_ms: 9000, artist: 'Example Band', album: 'Example Album' }]
      if (command === 'catalog_artwork') return 'data:image/jpeg;base64,/9j/'
      if (command === 'audio_open_managed') return nativeTrack
      if (command === 'player_recording') return { ...recording.recording, like: { active: false, pending: false, conflict: false } }
      if (command === 'audio_control') {
        const { action } = args as { action: { kind: string; position_ms?: number } }
        // A polled snapshot must report the same engine state as the last command.
        if (action.kind === 'play') nativeTrack = { ...nativeTrack, state: 'playing' }
        if (action.kind === 'seek') nativeTrack = { ...nativeTrack, position_ms: action.position_ms ?? nativeTrack.position_ms }
        return nativeTrack
      }
      return defaultInvoke(command, args)
    })
    await signIn()
    await vi.waitFor(() => expect(mount.querySelector('#local-player')?.textContent).toContain('Nothing playing'))
    expect(mount.querySelector('#audio-open')).toBeNull()
    mount.querySelector<HTMLButtonElement>('#open-downloads')!.click()
    const play = '[aria-label="Play Local test.wav offline"]'
    await vi.waitFor(() => expect(mount.querySelector(play)).not.toBeNull())
    expect(mount.querySelector('#downloads-panel')?.textContent).toContain('Example Band')
    expect(mount.querySelector('#downloads-panel')?.textContent).toContain('Example Album')
    await vi.waitFor(() => expect(mount.querySelector('#downloads-panel img')?.getAttribute('src')).toBe('data:image/jpeg;base64,/9j/'))
    mount.querySelector<HTMLButtonElement>(play)!.click()
    await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith('audio_open_managed', { recordingId: recording.recording.id }))
    await vi.waitFor(() => expect(mount.querySelector('#local-player')?.textContent).toContain('Local test.wav'))
    await vi.waitFor(() => expect(mount.querySelector('#player-download')?.getAttribute('aria-label')).toBe('Local test.wav downloaded'))
    await vi.waitFor(() => expect(mount.querySelector('#player-like')).not.toBeNull())
    mount.querySelector<HTMLButtonElement>('[aria-label="Play"]')!.click()
    await vi.waitFor(() => expect(mount.querySelector('[aria-label="Pause"]')).not.toBeNull())
    mount.querySelector<HTMLButtonElement>('#toggle-playback-panel')!.click()
    await nextTick()
    mount.querySelector<HTMLButtonElement>('#recent-tab')!.click()
    await vi.waitFor(() => expect(mount.querySelectorAll('#recent-playback-list li')).toHaveLength(1))
    const slider = mount.querySelector<HTMLInputElement>('#audio-position')!
    slider.value = '3000'
    slider.dispatchEvent(new Event('change', { bubbles: true }))
    await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith('audio_control', { action: { kind: 'seek', position_ms: 3000 } }))
    mount.querySelector<HTMLButtonElement>('#open-settings')!.click()
    await nextTick()
    expect(mount.querySelector('#local-player')?.textContent).toContain('Local test.wav')
    expect(invoke).not.toHaveBeenCalledWith('audio_control', { action: { kind: 'stop' } })
  })

  it('opens the local file for a queued recording by catalogue ID', async () => {
    const defaultInvoke = vi.mocked(invoke).getMockImplementation()!
    const local = { title: 'Moonlit.wav', state: 'paused', position_ms: 0, duration_ms: 9000, can_seek: true, volume: 0.6 }
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'catalog_page') return { items: [recording], next_cursor: null }
      if (command === 'audio_open' || command === 'audio_control') return local
      if (command === 'lyrics_resolve') return {
        text: { format: 'lrc', lines: [{ timestamp_ms: 2000, text: 'Fixture chorus' }], offset_ms: 100 },
        error: null,
        cached: true,
      }
      return defaultInvoke(command, args)
    })
    await signIn()
    await openCatalogLibrary()
    await openTrackMenu('Moonlit Signal')
    const add = '[aria-label="Add Moonlit Signal to queue"]'
    await vi.waitFor(() => expect(mount.querySelector(add)).not.toBeNull())
    mount.querySelector<HTMLButtonElement>(add)!.click()
    await openQueueAction('Moonlit Signal', 'Open local file for Moonlit Signal')
    await vi.waitFor(() => expect(mount.querySelector('#local-player')?.textContent).toContain(local.title))
    expect(invoke).toHaveBeenCalledWith('audio_open', { recordingId: recording.recording.id })
    await vi.waitFor(() => mount.querySelector<HTMLButtonElement>('#toggle-lyrics')!.click())
    await vi.waitFor(() => expect(mount.querySelector('#lyrics-panel')?.textContent).toContain('Fixture chorus'))
    expect(mount.querySelector('#local-player #lyrics-panel')).toBeNull()
    expect(mount.querySelector('#playback-panel')).toBeNull()
    expect(mount.querySelector('#toggle-playback-panel')?.getAttribute('aria-expanded')).toBe('false')
    expect(invoke).toHaveBeenCalledWith('lyrics_resolve', { recordingId: recording.recording.id, query: expect.objectContaining({ title: recording.recording.title }) })
    mount.querySelector<HTMLButtonElement>('#lyrics-panel li button')!.click()
    await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith('audio_control', { action: { kind: 'seek', position_ms: 2100 } }))
    mount.querySelector<HTMLButtonElement>('#toggle-playback-panel')!.click()
    await nextTick()
    expect(mount.querySelector('#lyrics-panel')).toBeNull()
    expect(mount.querySelector('#playback-panel')).not.toBeNull()
  })

  it('shows recent recordings and filters and paginates server search results', async () => {
    const defaultInvoke = vi.mocked(invoke).getMockImplementation()!
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command !== 'catalog_page') return defaultInvoke(command, args)
      const { view, cursor } = args as { view: { kind: string; filter?: string }; cursor: string | null }
      if (view.kind === 'recent') return { items: [recording], next_cursor: null }
      if (view.filter === 'release') {
        return { items: [{ kind: 'release', release: { id: 'release-1', title: 'Moon Album', artists: recording.recording.artists } }], next_cursor: null }
      }
      if (view.filter === 'artist') {
        return { items: [{ kind: 'artist', artist: recording.recording.artists[0] }], next_cursor: null }
      }
      return cursor
        ? { items: [{ ...recording, recording: { ...recording.recording, id: 'another', title: 'Moon at Dawn' } }], next_cursor: null }
        : { items: [recording], next_cursor: 'search-cursor' }
    })
    await signIn()
    expect(mount.querySelector('main section[aria-label="Recently added to the catalog"]')).toBeNull()
    await openCatalogLibrary()
    await vi.waitFor(() => expect(mount.querySelector('main')?.textContent).toContain('Moonlit Signal'))
    enter('#catalog-query', 'moon')
    submit('#catalog-search')
    await vi.waitFor(() => expect(mount.querySelector('#catalog-more')).not.toBeNull())
    mount.querySelector<HTMLButtonElement>('#catalog-more')!.click()
    await vi.waitFor(() => expect(mount.querySelector('main')?.textContent).toContain('Moon at Dawn'))
    expect(invoke).toHaveBeenCalledWith('catalog_page', { view: { kind: 'search', query: 'moon', seed: true }, cursor: 'search-cursor', requestId: expect.any(String) })
    mount.querySelector<HTMLButtonElement>('[data-catalog-filter=artist]')!.click()
    await vi.waitFor(() => expect(mount.querySelector('main')?.textContent).toContain('Meadow Lines'))
    await vi.waitFor(() => expect(mount.querySelector('main')?.textContent).not.toContain('Moonlit Signal'))
    expect(invoke).toHaveBeenCalledWith('catalog_page', { view: { kind: 'search', query: 'moon', filter: 'artist', seed: true }, cursor: null, requestId: expect.any(String) })
    mount.querySelector<HTMLButtonElement>('[data-catalog-filter=release]')!.click()
    await vi.waitFor(() => expect(mount.textContent).toContain('Moon Album'))
    expect(invoke).toHaveBeenCalledWith('catalog_page', { view: { kind: 'search', query: 'moon', filter: 'release', seed: true }, cursor: null, requestId: expect.any(String) })
    const player = mount.querySelector('#local-player')
    const requests = vi.mocked(invoke).mock.calls.filter(([name]) => name === 'catalog_page').length
    history.back()
    await vi.waitFor(() => expect(location.hash).toContain('filter=artist'))
    history.back()
    await vi.waitFor(() => expect(mount.querySelector('main')?.textContent).toContain('Moon at Dawn'))
    expect(mount.querySelector('#local-player')).toBe(player)
    expect(vi.mocked(invoke).mock.calls.filter(([name]) => name === 'catalog_page')).toHaveLength(requests)
    history.forward()
    await vi.waitFor(() => expect(location.hash).toContain('filter=artist'))
    expect(mount.querySelector('#local-player')).toBe(player)
  })

  it('searches an external source and plays audio directly through the native player', async () => {
    const fallback = vi.mocked(invoke).getMockImplementation()!
    const track = { provider: 'youtube', external_id: 'abcdefghijk', title: 'External track', channel: 'Artist', duration_ms: 120000 }
    const audio = { title: track.title, state: 'playing', position_ms: 0, duration_ms: 120000, can_seek: true, volume: 0.6 }
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'catalog_page') return { items: [], next_cursor: null }
      if (command === 'search_music') return (args as { provider: string }).provider === 'youtube_music' ? [track] : []
      if (command === 'lookup_music_sources') return []
      if (command === 'audio_open_external' || command === 'audio_control') return audio
      return fallback(command, args)
    })
    await signIn()
    enter('#catalog-query', 'external')
    submit('#catalog-search')
    await vi.waitFor(() => expect(mount.querySelector('#external-search')?.textContent).toContain(track.title))
    expect(invoke).toHaveBeenCalledWith('search_music', { provider: 'youtube_music', query: 'external' })
    expect(mount.querySelector('#search-youtube')).toBeNull()
    const play = mount.querySelector<HTMLButtonElement>('[aria-label="Play External track from YouTube Music"]')!
    expect(play.disabled).toBe(false)
    expect(mount.querySelector('#external-audio-permission')).toBeNull()
    play.click()
    await vi.waitFor(() => expect(mount.querySelector('#local-player')?.textContent).toContain(track.title))
    await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith('audio_open_external', { provider: 'youtube', externalId: track.external_id, title: track.title }))
  })

  it('merges known source identities while keeping distinct external candidates', async () => {
    const fallback = vi.mocked(invoke).getMockImplementation()!
    const known = { provider: 'youtube', external_id: 'abcdefghijk', title: 'Video title', channel: 'Uploader', duration_ms: 120000 }
    const unknown = { ...known, external_id: 'ABCDEFGHIJK', title: 'Moonlit Signal' }
    const second = { ...recording.recording, id: '7b30b7df-2c27-4a0a-84ac-6bb694771184', title: 'Another canonical track' }
    const secondSource = { ...known, external_id: '0123456789A' }
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'catalog_page') return { items: [recording], next_cursor: null }
      if (command === 'search_music') return (args as { query: string }).query === 'moon' ? [known, unknown, secondSource, known] : []
      if (command === 'lookup_music_sources') return [
        { external_key: known.external_id, recording: recording.recording },
        { external_key: secondSource.external_id, recording: second },
      ]
      return fallback(command, args)
    })
    await signIn()
    enter('#catalog-query', 'moon')
    submit('#catalog-search')
    await vi.waitFor(() => expect(mount.querySelector('#search-audio-files')).not.toBeNull())
    expect(invoke).not.toHaveBeenCalledWith('search_music', expect.anything())
    mount.querySelector<HTMLButtonElement>('#search-audio-files')!.click()
    await vi.waitFor(() => expect(mount.querySelector('main')?.textContent).toContain(second.title))
    expect(invoke).toHaveBeenCalledWith('lookup_music_sources', {
      provider: 'youtube', externalKeys: [known.external_id, unknown.external_id, secondSource.external_id],
    })
    expect(mount.querySelectorAll('main [aria-label="More actions for Moonlit Signal"]')).toHaveLength(2)
    expect(mount.querySelectorAll('#external-search [aria-label="More actions for Moonlit Signal"]')).toHaveLength(1)
    expect(mount.querySelector('#external-search')?.textContent).not.toContain(known.title)
    expect(mount.querySelector('#external-search [aria-label="Add Moonlit Signal to catalog"]')).not.toBeNull()
    enter('#catalog-query', 'different')
    submit('#catalog-search')
    await vi.waitFor(() => expect(mount.querySelector('main')?.textContent).not.toContain(second.title))
  })

  it('searches both YouTube surfaces using the same source identity and preserves partial results', async () => {
    const fallback = vi.mocked(invoke).getMockImplementation()!
    const track = { provider: 'youtube', external_id: 'abcdefghijk', title: 'Music result', channel: 'Artist', duration_ms: 120000 }
    let unavailable = false
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'catalog_page') return { items: [], next_cursor: null }
      if (command === 'search_music') {
        if (['hitmos_fm', 'soundcloud'].includes((args as { provider: string }).provider)) return []
        if ((args as { provider: string }).provider === 'youtube_music') {
          if (unavailable) throw new Error('PROVIDER_TIMEOUT')
          return [track]
        }
        return [{ ...track, title: 'Video result' }]
      }
      if (command === 'lookup_music_sources') return []
      return fallback(command, args)
    })
    await signIn()
    enter('#catalog-query', 'music')
    submit('#catalog-search')
    await vi.waitFor(() => expect(mount.querySelector('[aria-label="Play Music result from YouTube Music"]')).not.toBeNull())
    expect(invoke).toHaveBeenCalledWith('search_music', { provider: 'youtube_music', query: 'music' })
    await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith('search_music', { provider: 'youtube', query: 'music' }))
    await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith('search_music', { provider: 'soundcloud', query: 'music' }))
    expect(invoke).toHaveBeenCalledWith('lookup_music_sources', { provider: 'youtube', externalKeys: [track.external_id] })
    expect(mount.querySelector('#external-search')?.textContent).not.toContain('Video result')
    unavailable = true
    submit('#catalog-search')
    await vi.waitFor(() => expect(mount.querySelector('#external-search')?.textContent).toContain('Video result'))
    await vi.waitFor(() => expect(mount.querySelector('#external-search')?.textContent).toContain('Some sources were unavailable: YouTube Music'))
  })

  it('publishes confirmed external metadata without treating the channel as an artist', async () => {
    const fallback = vi.mocked(invoke).getMockImplementation()!
    const track = { provider: 'youtube', external_id: 'abcdefghijk', title: 'External track', channel: 'Uploader', duration_ms: 120000 }
    const canonical = { ...recording.recording, title: 'External track' }
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'catalog_page') return { items: [], next_cursor: null }
      if (command === 'search_music') return [track]
      if (command === 'lookup_music_sources') return []
      if (command === 'publish_external_recording') return canonical
      return fallback(command, args)
    })
    await signIn()
    enter('#catalog-query', 'external')
    submit('#catalog-search')
    await vi.waitFor(() => expect(mount.querySelector('[aria-label="Add External track to catalog"]')).not.toBeNull())
    mount.querySelector<HTMLButtonElement>('[aria-label="Add External track to catalog"]')!.click()
    await nextTick()
    expect(mount.querySelector<HTMLInputElement>('#external-artist')?.value).toBe('')
    enter('#external-artist', 'Artist')
    submit('#publish-external-recording')
    await vi.waitFor(() => expect(mount.querySelector('#publish-external-recording')).toBeNull())
    expect(invoke).toHaveBeenCalledWith('publish_external_recording', {
      operationId: expect.any(String),
      input: { title: track.title, artists: ['Artist'], duration_ms: track.duration_ms, version_kind: 'unknown', source: { provider: 'youtube', external_key: track.external_id } },
    })
  })

  it('plays a saved source directly by recording ID', async () => {
    const fallback = vi.mocked(invoke).getMockImplementation()!
    const canonical = recording.recording
    const audio = { title: canonical.title, state: 'playing', position_ms: 0, duration_ms: 120000, can_seek: true, volume: 0.6 }
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'catalog_page') return { items: [recording], next_cursor: null }
      if (command === 'audio_open_catalog_source' || command === 'audio_control') return audio
      return fallback(command, args)
    })
    await signIn()
    await openCatalogLibrary()
    const selector = 'main [aria-label="Play Moonlit Signal"]'
    await vi.waitFor(() => expect(mount.querySelector(selector)).not.toBeNull())
    expect(invoke).not.toHaveBeenCalledWith('audio_open_catalog_source', expect.anything())
    mount.querySelector<HTMLButtonElement>(selector)!.click()
    expect(mount.querySelector('#catalog-source-playback')).toBeNull()
    await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith('audio_open_catalog_source', { recordingId: canonical.id, searchUnregistered: true }))
    await vi.waitFor(() => expect(mount.querySelector('#local-player')?.textContent).toContain(canonical.title))
  })

  it('saves audio directly and plays a managed download without resolving a source', async () => {
    const fallback = vi.mocked(invoke).getMockImplementation()!
    const canonical = recording.recording
    const saved = { recording_id: canonical.id, title: canonical.title, size_bytes: 1048576, duration_ms: 120000 }
    let ready = false
    let finish!: () => void
    const downloadFinished = new Promise<void>(resolve => { finish = resolve })
    const audio = { title: canonical.title, state: 'playing', position_ms: 0, duration_ms: 120000, can_seek: true, volume: 0.6 }
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'catalog_page') return { items: [recording], next_cursor: null }
      if (command === 'download_start') {
        await downloadFinished
        ready = true
        return undefined
      }
      if (command === 'download_status') return ready ? { recording_id: canonical.id, phase: 'ready', bytes: saved.size_bytes, error: null } : null
      if (command === 'download_list') return ready ? [saved] : []
      if (command === 'audio_open_managed' || command === 'audio_control') return audio
      return fallback(command, args)
    })
    await signIn()
    await openCatalogLibrary()
    const selector = 'main [aria-label="Download Moonlit Signal"]'
    await vi.waitFor(() => expect(mount.querySelector(selector)).not.toBeNull())
    mount.querySelector<HTMLButtonElement>(selector)!.click()
    await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith('download_start', { recordingId: canonical.id }))
    await vi.waitFor(() => expect(mount.querySelector('main [aria-label="Downloading Moonlit Signal"]')?.getAttribute('aria-busy')).toBe('true'))
    expect(mount.querySelector('#catalog-source-playback')).toBeNull()
    finish()
    await vi.waitFor(() => expect(mount.querySelector('main [aria-label="Moonlit Signal downloaded"]')).not.toBeNull())
    mount.querySelector<HTMLButtonElement>('#open-downloads')!.click()
    const playSelector = '[aria-label="Play Moonlit Signal offline"]'
    await vi.waitFor(() => expect(mount.querySelector(playSelector)).not.toBeNull())
    mount.querySelector<HTMLButtonElement>(playSelector)!.click()
    await vi.waitFor(() => expect(invoke).toHaveBeenCalledWith('audio_open_managed', { recordingId: canonical.id }))
    expect(invoke).not.toHaveBeenCalledWith('audio_open_catalog_source', expect.anything())
  })

  it('shows cached reports for other devices on a recording without putting them in the queue', async () => {
    const defaultInvoke = vi.mocked(invoke).getMockImplementation()!
    const reports = [
      { device_id: android.id, state: 'available', updated_at: '2026-12-03T00:00:00Z' },
      { device_id: 'bbc8bd7d-2cab-45a1-9aff-660da64ddd49', state: 'removed', updated_at: '2026-12-02T00:00:00Z' },
    ]
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'catalog_page') return { items: [{ ...recording, device_reports: reports }], next_cursor: null, cached: true }
      return defaultInvoke(command, args)
    })
    await signIn()
    await openCatalogLibrary()
    await vi.waitFor(() => expect(mount.querySelector('main details summary')?.textContent).toContain('File reports from other devices'))
    const details = mount.querySelector<HTMLDetailsElement>('main details')!
    expect(details.open).toBe(false)
    expect(details.textContent).toContain(android.id)
    expect(details.textContent).toContain('File available')
    expect(details.textContent).toContain('File removed')
    expect(Array.from(details.querySelectorAll('time'), (time) => time.dateTime)).toEqual(reports.map((report) => report.updated_at))
    await openTrackMenu('Moonlit Signal')
    mount.querySelector<HTMLButtonElement>('[aria-label="Add Moonlit Signal to queue"]')!.click()
    await nextTick()
    expect(mount.querySelector('#playback-panel')?.textContent).toContain('Moonlit Signal')
    expect(mount.querySelector('#playback-panel details')).toBeNull()
    expect(JSON.stringify(localStorage)).not.toContain('device_reports')
  })

  it('queues an offline like and removes it from the liked list when unliked', async () => {
    const connectivity = vi.spyOn(navigator, 'onLine', 'get').mockReturnValue(false)
    onTestFinished(() => { connectivity.mockRestore() })
    const fallback = vi.mocked(invoke).getMockImplementation()!
    let liked = false
    let edited = false
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'catalog_page') {
        const view = (args as { view: { kind: string } }).view
        const item = { ...recording, recording: { ...recording.recording, like: { active: liked, pending: liked, conflict: false } } }
        return { items: view.kind === 'liked' && !liked ? [] : [item], next_cursor: null, cached: true, likes_pending: view.kind === 'liked' && edited }
      }
      if (command === 'set_liked') {
        liked = (args as { active: boolean }).active
        edited = true
        return null
      }
      return fallback(command, args)
    })
    await signIn()
    await openCatalogLibrary()
    const heart = '[aria-label="Like Moonlit Signal"]'
    await vi.waitFor(() => expect(mount.querySelector(heart)).not.toBeNull())
    mount.querySelector<HTMLButtonElement>(heart)!.click()
    await vi.waitFor(() => expect(mount.querySelector(heart)?.getAttribute('aria-pressed')).toBe('true'))
    expect(mount.querySelector('main')?.textContent).toContain('Waiting to sync')
    expect(invoke).toHaveBeenCalledWith('set_liked', expect.objectContaining({ recordingId: recording.recording.id, active: true }))
    mount.querySelector<HTMLButtonElement>('#library-liked-tracks')!.click()
    await nextTick()
    await vi.waitFor(() => expect(mount.querySelector(heart)?.getAttribute('aria-pressed')).toBe('true'))
    mount.querySelector<HTMLButtonElement>(heart)!.click()
    await vi.waitFor(() => expect(mount.querySelector('main')?.textContent).toContain('No liked tracks yet.'))
    expect(mount.querySelector('main')?.textContent).toContain('Like changes are waiting to sync.')
    expect(invoke).toHaveBeenCalledWith('set_liked', expect.objectContaining({ recordingId: recording.recording.id, active: false }))
    expect(invoke).not.toHaveBeenCalledWith('sync_snapshot', expect.anything())
  })

  it('opens liked tracks from the compact and expanded library', async () => {
    const fallback = vi.mocked(invoke).getMockImplementation()!
    const readLikes = vi.fn()
      .mockRejectedValueOnce('SERVER_UNREACHABLE')
      .mockResolvedValueOnce({ items: [recording], next_cursor: null, cached: true })
      .mockResolvedValueOnce({ items: [], next_cursor: null, cached: true })
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'catalog_page' && (args as { view: { kind: string } }).view.kind === 'liked') return readLikes()
      return fallback(command, args)
    })
    await signIn()
    mount.querySelector<HTMLButtonElement>('#toggle-media-library')!.click()
    await nextTick()
    mount.querySelector<HTMLButtonElement>('#library-liked-tracks')!.click()
    await vi.waitFor(() => expect(mount.querySelector('main')?.textContent).toContain('Moonlit Signal'))
    expect(mount.querySelector('main h1')?.textContent?.trim()).toBe('Liked tracks')
    expect(mount.querySelector('main')?.textContent).not.toContain('Showing the local copy.')
    expect(readLikes).toHaveBeenCalledTimes(2)
    expect(invoke).toHaveBeenCalledWith('sync_snapshot', expect.anything())

    mount.querySelector<HTMLButtonElement>('#toggle-media-library')!.click()
    await nextTick()
    mount.querySelector<HTMLButtonElement>('#library-liked-tracks')!.click()
    await vi.waitFor(() => expect(mount.querySelector('main')?.textContent).toContain('No liked tracks yet.'))
    expect(mount.querySelector('main')?.textContent).not.toContain('Moonlit Signal')
  })

  it('shows cached recordings without a technical notice and restarts paging when they change', async () => {
    const defaultInvoke = vi.mocked(invoke).getMockImplementation()!
    const latest = { ...recording, recording: { ...recording.recording, id: 'latest', title: 'Moon at Dawn' } }
    let updated = false
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command !== 'catalog_page') return defaultInvoke(command, args)
      const { cursor, view } = args as { cursor: string | null; view: { kind: string } }
      if (view.kind !== 'recent') return { items: [], next_cursor: null }
      if (cursor) {
        updated = true
        // eslint-disable-next-line prefer-promise-reject-errors -- Tauri rejects with the serialized error code.
        return Promise.reject('SYNC_CONFLICT')
      }
      return updated
        ? { items: [latest], next_cursor: null, cached: true }
        : { items: [recording], next_cursor: 'catalog-cache:old', cached: true }
    })
    await signIn()
    await openCatalogLibrary()
    await vi.waitFor(() => expect(mount.querySelector('main')?.textContent).toContain('Moonlit Signal'))
    expect(mount.querySelector('main')?.textContent).not.toContain('Showing the local copy.')
    mount.querySelector<HTMLButtonElement>('#catalog-more')!.click()
    await vi.waitFor(() => expect(mount.querySelector('main')?.textContent).toContain('Moon at Dawn'))
    expect(mount.querySelector('main')?.textContent).not.toContain('Moonlit Signal')
  })

  it('ignores a late response from a superseded search', async () => {
    const defaultInvoke = vi.mocked(invoke).getMockImplementation()!
    let finishFirst!: (result: unknown) => void
    const first = new Promise((resolve) => { finishFirst = resolve })
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command !== 'catalog_page') return defaultInvoke(command, args)
      const { view } = args as { view: { query?: string } }
      return view.query === 'first' ? first : { items: [], next_cursor: null }
    })
    await signIn()
    enter('#catalog-query', 'first')
    submit('#catalog-search')
    enter('#catalog-query', 'second')
    submit('#catalog-search')
    await vi.waitFor(() => expect(mount.querySelector('main')?.textContent).toContain('No matches'))
    finishFirst({ items: [recording], next_cursor: null })
    await new Promise((resolve) => setTimeout(resolve, 0))
    expect(mount.querySelector('main')?.textContent).not.toContain('Moonlit Signal')
  })

  it('keeps an ordered queue across navigation and reopen', async () => {
    const defaultInvoke = vi.mocked(invoke).getMockImplementation()!
    const another = { ...recording, recording: { ...recording.recording, id: 'another', title: 'Moon at Dawn' } }
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'catalog_page') return { items: [recording, another], next_cursor: null }
      return defaultInvoke(command, args)
    })
    await signIn()
    await openCatalogLibrary()
    await openTrackMenu('Moonlit Signal')
    const first = '[aria-label="Add Moonlit Signal to queue"]'
    const second = '[aria-label="Add Moon at Dawn to queue"]'
    await vi.waitFor(() => expect(mount.querySelector(first)).not.toBeNull())
    mount.querySelector<HTMLButtonElement>(first)!.click()
    await openTrackMenu('Moon at Dawn')
    mount.querySelector<HTMLButtonElement>(second)!.click()
    await nextTick()
    await openQueueAction('Moon at Dawn', 'Move Moon at Dawn up')
    await nextTick()
    const queue = '#playback-panel ul'
    expect(mount.querySelector(queue)?.firstElementChild?.textContent).toContain('Moon at Dawn')
    mount.querySelector<HTMLButtonElement>('#open-settings')!.click()
    await nextTick()
    expect(mount.querySelector(queue)?.children).toHaveLength(2)
    mount.querySelector<HTMLButtonElement>('#recent-tab')!.click()
    await nextTick()
    expect(mount.querySelector('#playback-panel')?.textContent).toContain('Nothing played recently')
    mount.querySelector<HTMLButtonElement>('#queue-tab')!.click()
    await nextTick()
    expect(mount.querySelector(queue)?.children).toHaveLength(2)
    unmountApp()
    history.replaceState(null, '', location.pathname)
    mountApp()
    await vi.waitFor(() => expect(mount.querySelector('#auth-username')).not.toBeNull())
    await signIn()
    expect(mount.querySelector(queue)?.firstElementChild?.textContent).toContain('Moon at Dawn')
    await openQueueAction('Moonlit Signal', 'Remove Moonlit Signal from queue')
    await nextTick()
    expect(mount.querySelector(queue)?.children).toHaveLength(1)

    unmountApp()
    vi.mocked(invoke).mockImplementation(async (command, args) => {
      if (command === 'auth_connect') return { ...user, id: 'another-user', username: 'Another listener' }
      return defaultInvoke(command, args)
    })
    mountApp()
    await vi.waitFor(() => expect(mount.querySelector('#auth-username')).not.toBeNull())
    await signIn()
    expect(mount.querySelector(queue)).toBeNull()
  })
})
