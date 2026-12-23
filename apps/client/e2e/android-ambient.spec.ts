import { expect, test } from '@playwright/test'

for (const fixture of [{ width: 390, height: 844, locale: 'ru', library: 'Медиатека', play: 'Слушать все', queue: 'Очередь', home: 'Главная', back: 'Назад', open: 'Открыть плеер' }, { width: 320, height: 640, locale: 'en', library: 'Library', play: 'Play all', queue: 'Queue', home: 'Home', back: 'Back', open: 'Open player' }]) {
  test(`Ambient Glass shell keeps one native queue across routes (${fixture.locale})`, async ({ page }, info) => {
    await page.setViewportSize({ width: fixture.width, height: fixture.height })
    await page.addInitScript(({ locale }) => {
      localStorage.setItem('meowwave.locale', locale)
      Reflect.set(window, 'isTauri', true)
      Reflect.set(window, 'ambientQueueCalls', [])
      const entry = { id: 'entry', recording_id: 'track', title: 'Go-Getters', artist: 'Mori Calliope', duration_ms: 196000 }
      const state = { loaded: true, queue_id: 'q', revision: 1, sequence: 1, size: 0, current: null as typeof entry | null, position_ms: 0, duration_ms: 0, playing: false, play_when_ready: false, buffering: false, shuffle: false, repeat: 0, error: null, items: [] as typeof entry[], next_offset: null }
      const playlist = { id: 'playlist', title: 'Anime On Replay', item_count: 76 }
      Reflect.set(window, '__TAURI_INTERNALS__', {
        async invoke(name: string, args: Record<string, unknown>) {
          if (name === 'native_runtime') return { platform: 'android', architecture: 'aarch64', version: '0.1.0', capabilities: {} }
          if (name === 'android_auth_status') return { state: 'signed_in', username: 'Listener', server_url: 'https://music.example.test/', account_id: 'a', server_id: 's', device_id: 'd', offline: false, notice: null, must_change_password: false }
          if (name === 'android_sync_status') return { state: 'ready', recordings: 100, playlists: 1, likes: 1, pending: 0, conflicts: 0, staged: 0 }
          if (name === 'android_sync_playlist_list') return { items: [playlist], next_offset: null }
          if (name === 'android_sync_playlist_read') return { playlist_id: playlist.id, playlist, items: [{ id: 'item', recording_id: 'track' }], next_offset: null, pending: false, conflict: false }
          if (name === 'android_sync_recording') return { requested_id: 'track', canonical_id: 'track', recording: { id: 'track', title: entry.title, artists: [{ name: entry.artist }] } }
          if (name === 'android_sync_like_state') return { active: true, version: 1, pending: false, conflict: false }
          if (name === 'android_download_control') return { items: [], settings: { auto_liked: false, wifi_only: true, auto_cleanup: true, quota_bytes: 5368709120 }, ready_count: 0, saved_bytes: 0, total: 0, next_offset: null }
          if (name === 'android_playback_queue') {
            Reflect.get(window, 'ambientQueueCalls').push(args)
            Object.assign(state, { size: 76, current: entry, duration_ms: 196000, position_ms: 42100, playing: true, play_when_ready: true, items: [entry] })
          }
          if (name.startsWith('android_playback_')) return { ...state, sequence: ++state.sequence }
          throw new Error(`unimplemented ${name}`)
        },
      })
    }, fixture)
    await page.goto('/')
    await expect(page.getByRole('heading', { name: fixture.home, exact: true })).toBeVisible()
    await expect(page.getByText('Anime On Replay', { exact: true })).toBeVisible()
    await page.screenshot({ path: info.outputPath('mobile-home.png') })
    await page.getByRole('button', { name: /Anime On Replay/ }).click()
    await expect(page.getByText('Go-Getters', { exact: true })).toBeVisible()
    await page.screenshot({ path: info.outputPath('mobile-playlist.png') })
    await page.getByRole('button', { name: fixture.play, exact: true }).click()
    await page.getByRole('button', { name: fixture.open, exact: true }).click()
    await expect(page.getByRole('slider')).toBeVisible()
    await page.screenshot({ path: info.outputPath('mobile-full-player.png') })
    await page.getByRole('button', { name: fixture.queue, exact: true }).click()
    await expect(page.getByRole('heading', { name: fixture.queue, exact: true })).toBeVisible()
    await page.screenshot({ path: info.outputPath('mobile-queue.png') })
    await page.getByRole('button', { name: fixture.back, exact: true }).click()
    await expect(page.getByRole('slider')).toBeVisible()
    await expect.poll(() => page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true)
    expect(await page.evaluate(() => Reflect.get(window, 'ambientQueueCalls'))).toEqual([{ source: { source: 'playlist', playlist_id: 'playlist' }, shuffle: false, startRecordingId: null }])
  })
}
