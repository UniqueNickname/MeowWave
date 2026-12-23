import { expect, test } from '@playwright/test'

for (const locale of ['ru', 'en'] as const) {
  test(`source priorities and diagnostics fit the settings page in ${locale}`, async ({ page }, testInfo) => {
    const theme = 'dark'
    await page.setViewportSize({ width: locale === 'ru' ? 900 : 1866, height: 900 })
    const provider = {
      definition: {
        id: 'youtube', display_key: 'youtube', source: 'youtube', runtime: 'yt_dlp',
        windows: ['search', 'stream', 'download'], storage: ['download'], android: [],
        declared_domains: [], observation_coverage: 'unknown', default_automatic: true,
      },
      check_supported: true, last_check: null, last_search_error: null,
    }
    const soundcloud = { ...provider, definition: { ...provider.definition, id: 'soundcloud', display_key: 'soundcloud', source: 'soundcloud' } }
    let reads = 0
    let settingsReads = 0
    await page.exposeFunction('statisticsRead', () => { reads++ })
    await page.exposeFunction('settingsRead', () => { settingsReads++ })
    await page.addInitScript(({ theme, locale, provider, soundcloud }) => {
      localStorage.setItem('meowwave.theme', theme)
      localStorage.setItem('meowwave.locale', locale)
      Reflect.set(window, 'isTauri', true)
      Reflect.set(window, '__TAURI_INTERNALS__', {
        async invoke(command: string, args?: { operation?: string }) {
          if (command === 'native_runtime') return { platform: 'windows', architecture: 'x86_64', version: '0.1.0' }
          if (command === 'auth_connect') return { id: 'fixture-user', username: 'Listener', role: 'admin', status: 'active', version: 1 }
          if (command === 'playlist_page' || command === 'catalog_page') return { items: [], next_cursor: null }
          if (command === 'followed_artists' || command === 'download_queue') return []
          if (command === 'import_jobs') return { scope: 'fixture', jobs: [] }
          if (command === 'music_source_settings') {
            if (!args?.operation) await Reflect.get(window, 'settingsRead')()
            return { scope_token: 'fixture', invalid_policy: false, policy: { playback: {}, download: {} }, providers: [provider, soundcloud, ...['bandcamp', 'netease', 'hitmos_fm'].map(id => ({ ...provider, definition: { ...provider.definition, id, display_key: id, source: id } }))], observed_domains: [] }
          }
          if (command === 'storage_admin_source_statistics') {
            return {
              files: [
                { origin: 'unknown', files: 595, bytes: 9700000000 },
                { origin: 'youtube', files: 396, bytes: 1200000000 },
                { origin: 'soundcloud', files: 200, bytes: 713400000 },
                { origin: 'import', files: 1, bytes: 12000000 },
              ],
              operations: {}, window_hours: 24, event_limit: 4096,
            }
          }
          if (command === 'music_source_statistics') {
            await Reflect.get(window, 'statisticsRead')()
            return {
              files: [
                { origin: 'youtube', files: 1181, bytes: 11600000000 },
                { origin: 'import', files: 4, bytes: 57000000 },
                { origin: 'unknown', files: 2, bytes: 320000 },
              ],
              operations: { youtube: { download: {
                outcomes: { success: 3, timeout: 1, canceled: 1 }, attempts: 4,
                successes: 3, failures: 1, samples: 3, mean_ms: 5600, last_error: 'timeout', last_error_at_ms: 1700000000000,
              } } },
              window_hours: 24, event_limit: 2048,
            }
          }
          return null
        },
      })
    }, { theme, locale, provider, soundcloud })
    await page.goto('/')
    await page.locator('#auth-username').fill('Listener')
    await page.locator('#auth-password').fill('synthetic password for test')
    await page.locator('#auth-password').press('Enter')
    if (locale === 'en') {
      const expand = page.getByRole('button', { name: 'Expand your library' })
      if (await expand.isVisible()) await expand.click()
    }
    await page.locator('#open-settings').click()
    await page.locator('#open-source-settings').click()
    const panel = page.locator('#source-statistics')
    const playbackToggle = page.locator('#source-youtube-playback')
    await expect(playbackToggle).toBeVisible()
    if (locale === 'en') {
      const header = page.locator('[data-source-settings-header]')
      const scope = page.locator('[data-source-scope]')
      const playback = page.locator('section[aria-labelledby="sources-playback-title"]')
      async function rect(selector: import('@playwright/test').Locator) {
        const box = (await selector.boundingBox())!
        return Object.fromEntries(Object.entries(box).map(([name, value]) => [name, Math.round(value)]))
      }
      await expect.poll(() => rect(header)).toEqual({ x: 304, y: 100, width: 1542, height: 58 })
      await expect.poll(() => rect(scope)).toEqual({ x: 1472, y: 100, width: 374, height: 58 })
      await expect.poll(async () => Math.round((await playback.boundingBox())!.x)).toBe(324)
      await expect.poll(async () => Math.abs((await playback.boundingBox())!.y - 280)).toBeLessThanOrEqual(2)
    }
    await expect(panel).toHaveCount(0)
    expect(reads).toBe(0)
    await playbackToggle.click()
    await expect(playbackToggle).toHaveAttribute('aria-checked', 'false')
    const fullReads = settingsReads
    await page.screenshot({ path: testInfo.outputPath(`priorities-${locale}.png`), fullPage: true, animations: 'disabled' })
    await page.locator('#open-source-diagnostics').click()
    await expect(page.locator('#source-provider-title')).toBeFocused()
    await expect(playbackToggle).toBeHidden()
    await expect(panel).toBeVisible()
    if (locale === 'en') {
      await page.getByRole('button', { name: 'SoundCloud', exact: true }).click()
    } else {
      await page.locator('#source-provider-select').click()
      await page.getByRole('option', { name: 'SoundCloud', exact: true }).click()
    }
    await expect(page.locator('#source-check-soundcloud')).toBeVisible()
    await expect(page.locator('#source-check-youtube')).toHaveCount(0)
    if (locale === 'en') {
      await expect.poll(() => reads).toBe(1)
      // Native details may deliver its initial toggle after the mount request
      // already completed. Re-delivery must not trigger another read.
      await expect(panel.getByText(/^75\s*%$/)).toBeVisible()
      await panel.evaluate(async (element) => {
        element.dispatchEvent(new Event('toggle'))
        await new Promise<void>(resolve => requestAnimationFrame(() => resolve()))
      })
      expect(reads).toBe(1)
    }
    else expect(reads).toBe(0)
    expect(settingsReads).toBe(fullReads)
    if (locale === 'ru') await panel.locator('summary').press('Enter')
    await expect(panel.getByText(/^75\s*%$/)).toBeVisible()
    await page.screenshot({ path: testInfo.outputPath(`diagnostics-${locale}.png`), fullPage: true, animations: 'disabled' })
    await expect(panel.getByText(/^75\s*%$/)).toBeVisible()
    await expect(panel.getByText(locale === 'en' ? 'Unknown origin' : 'Источник неизвестен')).toHaveCount(2)
    const tables = panel.getByRole('table')
    await expect(tables).toHaveCount(2)
    for (const table of [tables.first(), tables.last()]) {
      await expect(table.getByRole('columnheader')).toHaveCount(4)
      await expect(table.getByRole('rowheader', { name: locale === 'en' ? 'Imported file' : 'Импорт из файла' })).toBeVisible()
      await expect.poll(() => table.evaluate((node) => {
        const header = node.querySelectorAll('thead th')
        return [...node.querySelectorAll('tbody tr')].every(row =>
          [...row.children].every((cell, index) => {
            const bounds = cell.getBoundingClientRect()
            const column = header[index]!.getBoundingClientRect()
            return Math.abs(bounds.left - column.left) < 1 && Math.abs(bounds.right - column.right) < 1
          }))
      })).toBe(true)
    }
    const layout = await tables.evaluateAll(nodes => nodes.map((node) => {
      const { left, top, bottom } = node.getBoundingClientRect()
      return { left, top, bottom }
    }))
    expect(layout[0]!.left).toBeCloseTo(layout[1]!.left, 0)
    expect(layout[1]!.top).toBeGreaterThan(layout[0]!.bottom)
    await expect.poll(() => reads).toBe(1)
    await expect.poll(() => panel.evaluate(element => element.scrollWidth <= element.clientWidth + 1)).toBe(true)
    await panel.screenshot({ path: testInfo.outputPath(`statistics-${locale}.png`) })
    await page.locator('#back-source-priority').click()
    await expect(page.locator('#open-source-diagnostics')).toBeFocused()
    await expect(panel).toBeHidden()
    await expect(playbackToggle).toHaveAttribute('aria-checked', 'false')
    expect(settingsReads).toBe(fullReads)
    expect(reads).toBe(1)
    await page.locator('#toggle-playback-panel').click()
    await expect(page.locator('#playback-panel')).toBeVisible()
    await expect(playbackToggle).toBeVisible()
    await page.locator('main').first().evaluate(el => { el.scrollTop = 0 })
    await page.screenshot({ path: testInfo.outputPath(`priorities-queue-${locale}.png`), fullPage: true, animations: 'disabled' })
    await page.locator('#open-source-diagnostics').click()
    await expect(page.locator('#source-check-soundcloud')).toBeVisible()
    await expect(panel.getByText(/^75\s*%$/)).toBeVisible()
    expect(settingsReads).toBe(fullReads)
    expect(reads).toBe(1)
  })
}
