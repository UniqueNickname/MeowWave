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
      Reflect.set(window, 'mediaCalls', [])
      Reflect.set(window, 'mediaOffline', false)
      Reflect.set(window, 'mediaDisabled', false)
      const settings = { auto_liked: false, wifi_only: true, auto_cleanup: true, quota_bytes: 5368709120 }
      let items: Array<Record<string, unknown>> = []
      const playback = { loaded: true, queue_id: 'q', revision: 1, sequence: 1, size: 0, current: null, position_ms: 0, duration_ms: 0, playing: false, play_when_ready: false, buffering: false, shuffle: false, repeat: 0, error: null, items: [], next_offset: null }
      Reflect.set(window, '__TAURI_INTERNALS__', {
        async invoke(name: string, args: { command?: Record<string, unknown>, request?: Record<string, unknown>, source?: unknown }) {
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
          if (name === 'android_personal' && args.request?.action === 'media_work') {
            Reflect.get(window, 'mediaCalls').push(args.request)
            if (Reflect.get(window, 'mediaOffline')) throw new Error('SERVER_UNREACHABLE')
            if (Reflect.get(window, 'mediaDisabled') && args.request.kind === 'lyrics') return { enabled: false, total: 0, complete: 0, active: 0, pending: 0, failed: 0, missing: 0, not_queued: 0, items: [] }
            if (args.request.kind === 'artwork') return {
              total: 3, ready: 1, active: 1,
              items: [
                { source_digest: '1'.repeat(64), requested_at: 1700000000000, phase: 'processing' },
                { source_digest: '2'.repeat(64), requested_at: 1700000000000, phase: 'storage_unavailable' },
                { source_digest: '3'.repeat(64), requested_at: 1700000000000, phase: 'ready' },
              ],
            }
            const track = { recording_id: 'track', artist: 'Synthetic artist', album: null, duration_ms: 193000 }
            return args.request.kind === 'lyrics' ? {
              enabled: true, total: 3, complete: 1, active: 0, pending: 1, failed: 1, missing: 0, not_queued: 0,
              items: [{ ...track, recording_id: 'lyrics-waiting', title: 'Synthetic lyric pending', phase: 'pending' }, { ...track, recording_id: 'lyrics-error', title: 'Synthetic lyric retry', phase: 'retry' }, { ...track, title: 'Synthetic lyric ready', phase: 'ready' }],
            } : {
              enabled: true, total: 4, complete: 1, active: 1, pending: 1, failed: 0, missing: 0, not_queued: 1,
              items: [{ ...track, recording_id: 'embedding-active', title: 'Synthetic analysis active', phase: 'running' }, { ...track, recording_id: 'embedding-queued', title: 'Synthetic analysis queued', phase: 'queued' }, { ...track, recording_id: 'embedding-none', title: 'Synthetic analysis no task', phase: 'not_queued' }, { ...track, title: 'Synthetic analysis ready', phase: 'ready' }],
            }
          }
          if (name === 'android_lyrics_control') {
            Reflect.get(window, 'mediaCalls').push(args.command)
            return { result: { format: 'plain', text: 'Original synthetic test text', offset_ms: 0, cached: !!args.command?.local_only } }
          }
          if (name === 'android_download_control') {
            const command = args.command!
            if (command.action !== 'read') Reflect.get(window, 'downloadCalls').push({ name, command })
            if (command.action === 'enqueue') items = [
              { recording_id: 'queued-track', title: 'Synthetic transfer', artist: 'Fixture artist', state: 'downloading', size: 6400000, bytes: 3200000, error: null, mime: 'audio/flac', cover: null },
              { recording_id: 'failed-track', title: 'Synthetic error', artist: 'Fixture artist', state: 'failed', size: 0, bytes: 0, error: 'DOWNLOAD_NO_SPACE', mime: null, cover: null },
              { recording_id: 'track', title: 'BALALAIKA', artist: '9Lana', state: 'ready', size: 6400000, bytes: 6400000, error: null, mime: 'audio/flac', cover: null },
            ]
            if (command.action === 'upgrade') items.find(item => item.recording_id === 'track')!.upgrade = { state: 'not_better', bytes: 0, size: 0, error: null }
            if (command.action === 'configure') Object.assign(settings, command)
            if (command.action === 'cancel_all') items = items.map(item => item.state === 'ready' ? item : { ...item, state: 'canceled', bytes: 0, error: null })
            if (command.action === 'remove') items = items.filter(item => item.recording_id !== command.recording_id)
            const ready = items.filter(item => item.state === 'ready').length
            return { items, settings, ready_count: ready, saved_bytes: ready * 6400000, total: items.length, next_offset: null }
          }
          throw new Error(`unimplemented ${name}`)
        },
      })
    }, fixture)
    await page.goto('/')
    await page.getByRole('button', { name: fixture.locale === 'ru' ? 'Медиатека' : 'Library', exact: true }).click()
    await page.getByRole('button', { name: fixture.locale === 'ru' ? /Понравившиеся треки/ : /Liked tracks/ }).first().click()
    await page.getByRole('button', { name: fixture.download, exact: true }).click()
    await page.getByRole('button', { name: fixture.title, exact: true }).click()
    await expect(page.getByText(fixture.ready, { exact: false }).first()).toBeVisible()
    await expect(page.getByRole('progressbar').last()).toHaveAttribute('value', '3200000')
    await expect(page.getByText('Synthetic transfer', { exact: true })).toBeVisible()
    await expect(page.getByText('Synthetic error', { exact: true })).toBeVisible()
    await page.screenshot({ path: info.outputPath('android-download-queue.png'), fullPage: true })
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
    await page.locator('summary').filter({ hasText: fixture.locale === 'ru' ? /Настройки загрузок/ : /Download settings/ }).click()
    await page.getByRole('switch', { name: fixture.auto }).click()
    await page.locator('#download-quota').fill('12')
    await page.getByRole('button', { name: fixture.locale === 'ru' ? 'Сохранить настройки' : 'Save settings', exact: true }).click()
    await expect.poll(() => page.evaluate(() => Reflect.get(window, 'downloadCalls').at(-1).command)).toEqual({
      action: 'configure', auto_liked: true, wifi_only: true, auto_cleanup: true, quota_bytes: 12 * 1024 ** 3,
    })
    await page.screenshot({ path: info.outputPath('android-download-settings.png'), fullPage: true })
    await expect.poll(() => page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true)

    const lyrics = page.getByRole('tab', { name: fixture.locale === 'ru' ? 'Тексты песен' : 'Lyrics', exact: true })
    await lyrics.click()
    await expect(page.getByText('Synthetic lyric pending', { exact: true })).toBeVisible()
    await expect(page.getByRole('progressbar')).toHaveAttribute('value', '1')
    await page.getByRole('button', { name: fixture.locale === 'ru' ? 'Получить готовый текст' : 'Get published lyrics' }).click()
    await expect(page.getByText(fixture.locale === 'ru' ? 'Текст доступен на устройстве' : 'Lyrics available on this device', { exact: true })).toBeVisible()
    expect(await page.evaluate(() => Reflect.get(window, 'mediaCalls').filter((call: { action: string }) => call.action === 'read'))).toEqual([
      { action: 'read', recording_id: 'track', local_only: false }, { action: 'read', recording_id: 'track', local_only: true },
    ])
    await page.screenshot({ path: info.outputPath('android-download-lyrics.png'), fullPage: true })
    await lyrics.press('ArrowRight')
    await expect(page.getByText('Synthetic analysis active', { exact: true })).toBeVisible()
    await expect(page.getByText(fixture.locale === 'ru' ? 'Нет задания' : 'No task', { exact: true })).toBeVisible()
    await expect(page.getByRole('progressbar')).toHaveAttribute('value', '1')
    await expect(page.getByRole('progressbar')).toHaveAttribute('max', '4')
    await page.screenshot({ path: info.outputPath('android-download-embeddings.png'), fullPage: true })
    await page.getByRole('tab', { name: fixture.locale === 'ru' ? 'Обложки' : 'Artwork', exact: true }).click()
    await expect(page.getByText('11111111…11111111', { exact: true })).toBeVisible()
    await expect(page.getByText('22222222…22222222', { exact: true })).toBeVisible()
    await expect(page.getByRole('progressbar')).toHaveAttribute('value', '1')
    await expect(page.getByRole('progressbar')).toHaveAttribute('max', '3')
    await page.screenshot({ path: info.outputPath('android-download-artwork.png'), fullPage: true })
    const calls = await page.evaluate(() => Reflect.get(window, 'mediaCalls'))
    expect(calls.filter((call: { action: string }) => call.action === 'media_work').map((call: { kind: string }) => call.kind)).toEqual(expect.arrayContaining(['lyrics', 'embeddings', 'artwork']))
    await page.evaluate(() => Reflect.set(window, 'mediaOffline', true))
    await page.getByRole('button', { name: fixture.locale === 'ru' ? 'Обновить список' : 'Refresh downloads', exact: true }).click()
    await expect(page.getByText(fixture.locale === 'ru' ? 'Нет связи. Показано последнее полученное состояние.' : 'Connection lost. Showing the last received status.', { exact: true })).toBeVisible()
    await expect(page.getByText('11111111…11111111', { exact: true })).toBeVisible()
    await page.evaluate(() => { Reflect.set(window, 'mediaOffline', false); Reflect.set(window, 'mediaDisabled', true) })
    await lyrics.click()
    await expect(page.getByText(fixture.locale === 'ru' ? 'Общие тексты песен отключены на сервере.' : 'Shared lyrics are disabled on the server.', { exact: true })).toBeVisible()
    await expect(page.getByRole('progressbar')).toHaveCount(0)
    await expect(page.getByText('Synthetic lyric pending', { exact: true })).toHaveCount(0)
    await page.getByRole('tab', { name: fixture.locale === 'ru' ? 'Песни' : 'Songs', exact: true }).click()
    await expect(page.getByText('Synthetic transfer', { exact: true })).toBeVisible()
    await page.locator('#android-cancel-all-downloads').click()
    await expect(page.locator('#android-cancel-all-downloads')).toHaveCount(0)
    expect((await page.evaluate(() => Reflect.get(window, 'downloadCalls'))).at(-1).command).toEqual({ action: 'cancel_all' })
    await page.screenshot({ path: info.outputPath('android-download-canceled.png'), fullPage: true })
    await expect.poll(() => page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true)
  })
}
