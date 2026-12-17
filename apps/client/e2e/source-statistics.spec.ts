import { expect, test } from '@playwright/test'

for (const theme of ['light', 'dark'] as const) {
  test(`source statistics fit the settings page in ${theme} mode`, async ({ page }, testInfo) => {
    const locale = theme === 'light' ? 'ru' : 'en'
    await page.setViewportSize({ width: theme === 'light' ? 900 : 1360, height: 950 })
    const provider = {
      definition: {
        id: 'youtube', display_key: 'youtube', source: 'youtube', runtime: 'yt_dlp',
        windows: ['search', 'stream', 'download'], storage: ['download'], android: [],
        declared_domains: [], observation_coverage: 'unknown', default_automatic: true,
      },
      check_supported: true, last_check: null, last_search_error: null,
    }
    let reads = 0
    await page.exposeFunction('statisticsRead', () => { reads++ })
    await page.addInitScript(({ theme, locale, provider }) => {
      localStorage.setItem('meowwave.theme', theme)
      localStorage.setItem('meowwave.locale', locale)
      Reflect.set(window, 'isTauri', true)
      Reflect.set(window, '__TAURI_INTERNALS__', {
        async invoke(command: string) {
          if (command === 'native_runtime') return { platform: 'windows', architecture: 'x86_64', version: '0.1.0' }
          if (command === 'auth_connect') return { id: 'fixture-user', username: 'Listener', role: 'user', status: 'active', version: 1 }
          if (command === 'playlist_page' || command === 'catalog_page') return { items: [], next_cursor: null }
          if (command === 'followed_artists' || command === 'download_queue') return []
          if (command === 'import_jobs') return { scope: 'fixture', jobs: [] }
          if (command === 'music_source_settings') return {
            scope_token: 'fixture', invalid_policy: false, policy: { playback: {}, download: {} }, providers: [provider], observed_domains: [],
          }
          if (command === 'music_source_statistics') {
            await Reflect.get(window, 'statisticsRead')()
            return {
              files: [{ origin: 'youtube', files: 8, bytes: 1800000 }, { origin: 'unknown', files: 2, bytes: 320000 }],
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
    }, { theme, locale, provider })
    await page.goto('/')
    await page.locator('#auth-username').fill('Listener')
    await page.locator('#auth-password').fill('synthetic password for test')
    await page.locator('#auth-password').press('Enter')
    await page.locator('#open-settings').click()
    await page.locator('#open-source-settings').click()
    const panel = page.locator('#source-statistics')
    await expect(panel).toBeVisible()
    expect(reads).toBe(0)
    await panel.locator('summary').press('Enter')
    await expect(panel.getByText(/^75\s*%$/)).toBeVisible()
    await expect(panel.getByText(locale === 'en' ? 'Unknown origin' : 'Источник неизвестен')).toBeVisible()
    await expect.poll(() => reads).toBe(1)
    await expect.poll(() => panel.evaluate(element => element.scrollWidth <= element.clientWidth + 1)).toBe(true)
    await panel.screenshot({ path: testInfo.outputPath(`statistics-${theme}.png`) })
  })
}
