import { expect, test } from '@playwright/test'

for (const fixture of [
  { width: 390, height: 844, locale: 'ru', download: 'Скачать трек', ready: 'Скачано', remove: 'Удалить локальный файл', confirm: 'Удалить копию только с этого устройства?', all: 'Слушать все', title: 'Загрузки', auto: 'Скачивать понравившиеся автоматически', upgrade: 'Проверить качество в Storage', kept: 'Лучшей готовой версии нет. Текущая копия сохранена.' },
  { width: 320, height: 640, locale: 'en', download: 'Download track', ready: 'Saved locally', remove: 'Remove local file', confirm: 'Remove only this device’s copy?', all: 'Play all', title: 'Downloads', auto: 'Automatically save liked tracks', upgrade: 'Check quality in Storage', kept: 'No better ready file. Current copy is kept.' },
]) {
  test(`Android native offline downloads, settings and local removal (${fixture.locale})`, async ({ page }, info) => {
    await page.setViewportSize({ width: fixture.width, height: fixture.height })
    await page.addInitScript(({ locale }) => {
      localStorage.setItem('meowwave.locale', locale)
      Reflect.set(window, 'isTauri', true)
      Reflect.set(window, 'downloadCalls', [])
      const settings = { auto_liked: false, wifi_only: true, auto_cleanup: true, quota_bytes: 5368709120 }
      let items: Array<Record<string, unknown>> = []
      const playback = { loaded: true, queue_id: 'q', revision: 1, sequence: 1, size: 0, current: null, position_ms: 0, duration_ms: 0, playing: false, play_when_ready: false, buffering: false, shuffle: false, repeat: 0, error: null, items: [], next_offset: null }
      Reflect.set(window, '__TAURI_INTERNALS__', {
        async invoke(name: string, args: { command?: Record<string, unknown>, source?: unknown }) {
          if (name === 'native_runtime') return { platform: 'android', architecture: 'aarch64', version: '0.1.0', capabilities: {} }
          if (name === 'android_auth_status') return { state: 'signed_in', username: 'Listener', server_url: 'https://music.example.test/', account_id: 'a', server_id: 's', device_id: 'd', offline: false, notice: null, must_change_password: false }
          if (name === 'android_sync_playlist_list') return { items: [], next_offset: null }
          if (name === 'android_sync_status') return { state: 'ready', recordings: 100, playlists: 3, likes: 1, pending: 0, conflicts: 0, staged: 0 }
          if (name === 'android_sync_collection_page') return { items: [{ entity_id: 'track', pending: false, conflict: false, metadata: { id: 'track', title: 'BALALAIKA', artists: [{ name: '9Lana' }] } }], next_offset: null }
          if (name === 'android_playback_snapshot') return playback
          if (name === 'android_playback_queue') {
            Reflect.get(window, 'downloadCalls').push({ name, args })
            return playback
          }
          if (name === 'android_download_control') {
            const command = args.command!
            if (command.action !== 'read') Reflect.get(window, 'downloadCalls').push({ name, command })
            if (command.action === 'enqueue') items = [{ recording_id: 'track', title: 'BALALAIKA', artist: '9Lana', state: 'ready', size: 6400000, bytes: 6400000, error: null, mime: 'audio/flac', cover: null }]
            if (command.action === 'upgrade') items[0]!.upgrade = { state: 'not_better', bytes: 0, size: 0, error: null }
            if (command.action === 'configure') Object.assign(settings, command)
            if (command.action === 'remove') items = []
            return { items, settings, ready_count: items.length, saved_bytes: items.length * 6400000, total: items.length, next_offset: null }
          }
          throw new Error(`unimplemented ${name}`)
        },
      })
    }, fixture)
    await page.goto('/')
    await page.getByRole('button', { name: fixture.locale === 'ru' ? /Понравившиеся треки/ : /Liked tracks/ }).first().click()
    await page.getByRole('button', { name: fixture.download, exact: true }).click()
    await page.getByRole('button', { name: fixture.title, exact: true }).click()
    await expect(page.getByText(fixture.ready, { exact: false }).first()).toBeVisible()
    await page.getByRole('button', { name: fixture.all, exact: true }).last().click()
    const requests = await page.evaluate(() => Reflect.get(window, 'downloadCalls'))
    expect(requests[0].command).toEqual({ action: 'enqueue', recording_id: 'track', allow_metered: false })
    expect(requests[1].args.source).toEqual({ source: 'downloaded' })
    await page.getByRole('button', { name: fixture.upgrade, exact: true }).click()
    await expect(page.getByText(fixture.kept)).toBeVisible()
    await page.screenshot({ path: info.outputPath('android-upgrade-kept.png'), fullPage: true })
    expect((await page.evaluate(() => Reflect.get(window, 'downloadCalls')))[2].command).toEqual({ action: 'upgrade', recording_id: 'track', allow_metered: false })
    await page.getByRole('button', { name: fixture.remove, exact: true }).click()
    await expect(page.getByText(fixture.confirm)).toBeVisible()
    await page.screenshot({ path: info.outputPath('android-download-ready.png'), fullPage: true })
    await page.getByRole('button', { name: fixture.remove, exact: true }).last().click()
    await expect(page.getByText(fixture.confirm)).toHaveCount(0)
    await expect(page.getByRole('button', { name: fixture.remove, exact: true })).toHaveCount(0)
    await expect.poll(() => page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true)
  })
}
