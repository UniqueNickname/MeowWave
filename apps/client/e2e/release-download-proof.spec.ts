import { expect, test } from '@playwright/test'

test('verified release peer file is counted and plays locally without deletion or search', async ({ page }) => {
  await page.setViewportSize({ width: 1360, height: 900 })
  await page.addInitScript(() => {
    localStorage.setItem('meowwave.locale', 'en')
    localStorage.setItem('meowwave.theme', 'dark')
    const user = { id: 'fixture-user', username: 'Listener', role: 'user', status: 'active', version: 1 }
    const artist = { id: '31', name: 'Synthetic artist', artwork: null }
    const album = { id: '20', title: 'Synthetic album', artist, artwork: null, release_type: 'album' }
    const tracks = [
      { id: '101', title: 'First movement', artist, album, duration_ms: 100_000, explicit: false },
      { id: '102', title: 'Second movement', artist, album, duration_ms: 120_000, explicit: false },
    ]
    const file = {
      recording_id: '00000000-0000-4000-8000-000000000061',
      asset_id: '00000000-0000-4000-8000-000000000062',
      discovery_album_id: 'mc-a-20', discovery_track_id: 'mc-t-101',
      artist: artist.name, album: album.title, title: tracks[0]!.title,
      size_bytes: 4096, duration_ms: 100_000,
      file_details: { delivery: 'local_import', origin: null, audio: { container: 'flac', codec: 'flac', bitrate: null, sample_rate: 44100, bit_depth: 16 } },
    }
    const calls: { name: string; args?: Record<string, unknown> }[] = []
    Reflect.set(window, 'releaseProofCalls', calls)
    let generation = 1
    let opened = false
    const audio = () => ({ generation, title: opened ? file.title : null, track_id: opened ? file.recording_id : null,
      state: opened ? 'playing' : 'idle', position_ms: 0, duration_ms: opened ? file.duration_ms : null, can_seek: opened, volume: 0.5 })
    Reflect.set(window, 'isTauri', true)
    Reflect.set(window, '__TAURI_INTERNALS__', {
      async invoke(name: string, args?: Record<string, unknown>) {
        calls.push({ name, args })
        if (name === 'native_runtime') return { platform: 'windows', architecture: 'x86_64', version: '0.1' }
        if (name === 'auth_connect' || name === 'auth_profile') return user
        if (name === 'catalog_page' || name === 'playlist_page') return { items: [], next_cursor: null, cached: false }
        if (name === 'catalog_discovery') return {
          artists: [artist], albums: [album], tracks, partial: false, next_offset: null,
          ...(!args?.localOnly ? { verified_release_recording_pairs: {
            release_id: album.id, peer_release_id: 'mc-a-20', pairs: { '101': 'mc-t-101' },
          } } : {}),
        }
        if (name === 'download_inventory_snapshot') return args?.reconcile
          ? { revision: 'fixture', unavailable_ids: [] }
          : { revision: 'fixture', items: [file], preview_total: 1 }
        if (name === 'download_queue' || name === 'followed_artists' || name === 'saved_albums') return []
        if (name === 'discovery_track_states') return {}
        if (name === 'import_jobs') return { scope: 'fixture', jobs: [] }
        if (name === 'audio_open_managed') {
          opened = true
          generation = Number(args?.generation ?? generation + 1)
          return audio()
        }
        if (name === 'audio_control') return audio()
        return null
      },
      transformCallback() { return 0 },
    })
  })
  await page.goto('/#/discovery/album/20?title=Synthetic%20album')
  const login = page.locator('#auth-username')
  if (await login.isVisible()) {
    await login.fill('Listener')
    await page.locator('#auth-password').fill('synthetic fixture')
    await page.locator('#auth-password').press('Enter')
  }
  const first = page.locator('[data-discovery-track="101"]')
  await expect(first.getByRole('button', { name: /^First movement downloaded/ })).toBeDisabled()
  await expect(first.locator('[data-track-download-quality]')).toHaveText('FLAC')
  await expect(page.getByRole('button', { name: 'Download Synthetic album' })).toHaveAttribute('title', 'Downloaded 1/2')
  await first.getByRole('button', { name: 'Play First movement' }).click()
  const calls = () => page.evaluate(() => Reflect.get(window, 'releaseProofCalls') as { name: string; args?: Record<string, unknown> }[])
  await expect.poll(async () => (await calls()).filter(call => call.name === 'audio_open_managed').map(call => call.args?.recordingId))
    .toContain('00000000-0000-4000-8000-000000000061')
  expect((await calls()).filter(call => ['download_remove', 'download_start', 'audio_open_catalog_source', 'search_music'].includes(call.name))).toEqual([])
})
