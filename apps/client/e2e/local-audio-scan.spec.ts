import { expect, test } from '@playwright/test'

for (const { locale, theme, width } of [
  { locale: 'en', theme: 'dark', width: 1360 },
  { locale: 'ru', theme: 'light', width: 390 },
]) {
  test(`local scan previews and pages files without publishing: ${locale}, ${width}px`, async ({ page }, info) => {
    await page.setViewportSize({ width, height: 900 })
    await page.addInitScript(({ locale, theme }) => {
      localStorage.setItem('meowwave.locale', locale)
      localStorage.setItem('meowwave.theme', theme)
      Reflect.set(window, 'isTauri', true)
      const scanCalls: { operation: string; selection?: string; offset?: number }[] = []
      Reflect.set(window, 'scanCalls', scanCalls)
      let end: string | null = null
      Reflect.set(window, '__TAURI_INTERNALS__', {
        async invoke(name: string, args?: Record<string, unknown>) {
          if (name === 'native_runtime') return { platform: 'windows', version: '0.1' }
          if (name === 'auth_connect' || name === 'auth_profile') return { status: 'active', username: 'Listener', id: 'demo', role: 'user', version: 1 }
          if (name === 'import_jobs') return { scope: 'fixture', jobs: [] }
          if (name === 'download_inventory_snapshot') return { revision: 'first', items: [] }
          if (name === 'local_audio_scan') {
            const request = args?.request as { operation: string; selection?: string; offset?: number }
            scanCalls.push(request)
            if (request.operation === 'pick') {
              end = request.selection === 'files' ? 'completed' : null
              return { kind: 'started', id: 'local' }
            }
            if (request.operation === 'cancel') {
              end = 'canceled'
              return { kind: 'stopped' }
            }
            return { kind: 'page', offset: request.offset, total: 51, end, items: [{
              name: request.offset ? 'Last.flac' : 'Ocean.flac',
              tags: { title: request.offset ? 'Last song' : 'Ocean', album: 'Blue', artists: ['Artist'], album_artists: ['Artist'], composers: [], disc: 1, track: 2, duration_ms: 190000, cover: { bytes: 104, sha256: 'fixture' } },
              sidecars: [{ format: 'lrc', fingerprint: { bytes: 23, sha256: 'fixture' } }], issues: ['duplicate'],
            }] }
          }
          if (name === 'playlist_page' || name === 'catalog_page' || name === 'recommendations') return { items: [], next_cursor: null }
          if (name === 'download_queue' || name === 'followed_artists' || name === 'saved_albums') return []
          return null
        },
        transformCallback() { return 0 },
      })
    }, { locale, theme })

    const ru = locale === 'ru'
    await page.goto('/#/settings/transfer')
    const button = ru ? 'Локальное аудио' : 'Local audio'
    await page.getByRole('button', { name: button, exact: true }).click()
    const panel = page.getByRole('region', { name: button })
    await panel.getByRole('button', { name: ru ? 'Выбрать папки' : 'Select folders' }).click()
    await expect(panel.getByText('Ocean', { exact: true })).toBeVisible()
    await page.evaluate(() => { location.hash = '#/settings' })
    await expect(panel).toHaveCount(0)
    const pageCalls = () => page.evaluate(() => Reflect.get(window, 'scanCalls').filter((call: { operation: string }) => call.operation === 'page').length)
    const before = await pageCalls()
    await expect.poll(pageCalls).toBeGreaterThan(before)
    await page.evaluate(() => { location.hash = '#/settings/transfer' })
    await expect(panel.getByText('Ocean', { exact: true })).toBeVisible()
    expect(await page.evaluate(() => Reflect.get(window, 'scanCalls').filter((call: { operation: string }) => call.operation === 'cancel').length)).toBe(0)

    await panel.getByRole('button', { name: ru ? 'Остановить сканирование' : 'Stop scan' }).click()
    await expect(panel.getByRole('status')).toContainText(ru ? 'остановлено' : 'stopped')
    await panel.getByText(ru ? 'Сведения о файле' : 'File details', { exact: true }).click()
    await expect(panel.getByText('Ocean.flac')).toBeVisible()
    await expect(panel.getByText('.lrc', { exact: true })).toBeVisible()
    await panel.scrollIntoViewIfNeeded()
    await page.screenshot({ path: info.outputPath('scan-preview.png'), fullPage: true })
    await panel.getByRole('button', { name: ru ? 'Следующая страница' : 'Next page' }).click()
    await expect(panel.getByText('Last song')).toBeVisible()
    await panel.getByRole('button', { name: ru ? 'Выбрать аудиофайлы' : 'Select audio files' }).click()
    await expect(panel.getByRole('status')).toContainText(ru ? 'завершено' : 'complete')
    const calls = await page.evaluate(() => Reflect.get(window, 'scanCalls'))
    expect(calls.filter((c: { operation: string }) => c.operation === 'pick')).toEqual([
      { operation: 'pick', selection: 'folders' },
      { operation: 'pick', selection: 'files' },
    ])
  })
}
