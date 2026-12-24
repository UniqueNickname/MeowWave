import { expect, test } from '@playwright/test'

for (const fixture of [
  { width: 390, height: 844, locale: 'ru', all: 'Слушать все', shuffle: 'Перемешать все', pause: 'Пауза', play: 'Слушать', unavailable: 'Этого аудиофайла пока нет в Storage.' },
  { width: 320, height: 640, locale: 'en', all: 'Play all', shuffle: 'Shuffle all', pause: 'Pause', play: 'Play', unavailable: 'This audio file is not available in Storage yet.' },
]) {
  test(`Android native player uses complete collection and typed controls (${fixture.locale})`, async ({ page }, info) => {
    await page.setViewportSize({ width: fixture.width, height: fixture.height })
    await page.addInitScript(({ locale }) => {
      localStorage.setItem('meowwave.locale', locale)
      Reflect.set(window, 'isTauri', true)
      Reflect.set(window, 'playerCalls', [])
      const entry = { id: 'entry', recording_id: 'track', title: 'BALALAIKA', artist: '9Lana', duration_ms: 190000 }
      const state = { loaded: true, queue_id: 'queue', revision: 1, sequence: 0, size: 0, current: null as typeof entry | null, position_ms: 0, duration_ms: 0, playing: false, play_when_ready: false, buffering: false, shuffle: false, repeat: 0, error: null as string | null, items: [] as typeof entry[], next_offset: null }
      Reflect.set(window, '__TAURI_INTERNALS__', {
        async invoke(name: string, args: { shuffle?: boolean, control?: { action?: string } }) {
          Reflect.get(window, 'playerCalls').push({ name, args })
          if (name === 'native_runtime') return { platform: 'android', architecture: 'aarch64', version: '0.1.0', capabilities: {} }
          if (name === 'android_auth_status') return { state: 'signed_in', username: 'Listener', server_url: 'https://music.example.test/', account_id: 'a', server_id: 's', device_id: 'd', offline: false, notice: null, must_change_password: false }
          if (name === 'android_download_control') return { items: [], settings: { auto_liked: false, wifi_only: true, auto_cleanup: true, quota_bytes: 5368709120 }, ready_count: 0, saved_bytes: 0, total: 0, next_offset: null }
          if (name === 'android_sync_playlist_list') return { items: [], next_offset: null }
          if (name === 'android_sync_like_state') return { active: true, version: 1, pending: false, conflict: false }
          if (name === 'android_sync_status') return { state: 'ready', recordings: 100, playlists: 3, likes: 42, pending: 0, conflicts: 0, staged: 0 }
          if (name === 'android_sync_collection_page') return { items: [{ entity_id: 'track', pending: false, conflict: false, metadata: { id: 'track', title: 'BALALAIKA', artists: [{ name: '9Lana' }] } }], next_offset: 20 }
          if (name === 'android_playback_queue') {
            Object.assign(state, { size: 42, current: entry, duration_ms: 190000, position_ms: 12345, playing: true, play_when_ready: true, shuffle: args.shuffle, items: [entry], error: null })
          }
          if (name === 'android_playback_control') {
            if (args.control?.action === 'pause') Object.assign(state, { playing: false, play_when_ready: false })
            if (args.control?.action === 'play') Object.assign(state, { playing: true, play_when_ready: true })
            if (args.control?.action === 'next') Object.assign(state, { playing: false, play_when_ready: false, error: 'STORAGE_AUDIO_NOT_READY' })
          }
          if (name.startsWith('android_playback_')) return { ...state, sequence: ++state.sequence }
          throw new Error(`unimplemented ${name}`)
        },
      })
    }, fixture)
    await page.goto('/')
    await page.getByRole('button', { name: fixture.locale === 'ru' ? /Понравившиеся треки/ : /Liked tracks/ }).first().click()
    await page.getByRole('button', { name: fixture.all, exact: true }).first().click()
    await expect(page.getByRole('button', { name: fixture.pause })).toBeVisible()
    await expect(page.getByText('BALALAIKA', { exact: true }).first()).toBeVisible()
    await page.getByRole('button', { name: fixture.pause }).click()
    await expect(page.getByRole('button', { name: fixture.play, exact: true })).toBeVisible()
    await page.getByRole('button', { name: fixture.shuffle, exact: true }).first().click()
    await expect(page.getByRole('button', { name: fixture.pause })).toBeVisible()
    const requests = await page.evaluate(() => Reflect.get(window, 'playerCalls').filter((call: { name: string }) => call.name === 'android_playback_queue'))
    expect(requests.map((call: { args: unknown }) => call.args)).toEqual([
      { source: { source: 'liked' }, shuffle: false, startRecordingId: null },
      { source: { source: 'liked' }, shuffle: true, startRecordingId: null },
    ])
    await expect.poll(() => page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true)
    await page.screenshot({ path: info.outputPath('android-player-playing.png'), fullPage: true })
    await page.getByRole('button', { name: fixture.locale === 'ru' ? 'Открыть плеер' : 'Open player' }).click()
    await page.getByRole('button', { name: fixture.locale === 'ru' ? 'Следующий трек' : 'Next track' }).click()
    await expect(page.getByRole('alert')).toHaveText(fixture.unavailable)
    await page.screenshot({ path: info.outputPath('android-player-unavailable.png'), fullPage: true })
  })
}
