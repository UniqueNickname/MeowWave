import { expect, test } from '@playwright/test'

test('monochrome source card shows the challenge warning in diagnostics', async ({ page }) => {
  test.setTimeout(60_000)
  await page.addInitScript(() => {
    localStorage.setItem('meowwave.theme', 'dark')
    localStorage.setItem('meowwave.locale', 'ru')
    Reflect.set(window, 'isTauri', true)
    const account = { id: 'fixture-user', username: 'Listener', role: 'admin', status: 'active', version: 1 }
    const provider = (id: string) => ({
      definition: {
        id, display_key: id, source: id, runtime: 'native',
        windows: ['search', 'download'], storage: [], android: [],
        declared_domains: [{ pattern: 'conductor.monochrome.st', role: 'search', admission: 'existing_target' }],
        observation_coverage: 'unknown', default_automatic: true,
      },
      check_supported: true,
      last_check: null,
      last_search_error: null,
    })
    Reflect.set(window, '__TAURI_INTERNALS__', {
      async invoke(name: string) {
        if (name === 'native_runtime') return { platform: 'windows', version: '0.1.0' }
        if (name === 'auth_connect' || name === 'auth_profile') return account
        if (name === 'music_source_settings') {
          return {
            scope_token: 'fixture',
            policy: { playback: {}, download: {} },
            invalid_policy: false,
            providers: [provider('monochrome'), provider('flacora')],
            observed_domains: [],
          }
        }
        if (name === 'followed_artists' || name === 'download_queue') return []
        if (name === 'playlist_page' || name === 'catalog_page' || name === 'recommendations' || name === 'recommendation_cached') return { items: [], next_cursor: null }
        if (name === 'import_jobs') return { scope: 'fixture', jobs: [] }
        if (name === 'download_inventory_snapshot') return { revision: 'fixture', preview_total: 0, items: [] }
        if (name === 'audio_control') return { generation: 1, title: null, state: 'idle', position_ms: 0, can_seek: false, volume: 0.5 }
        return null
      },
      transformCallback() { return 0 },
    })
  })
  await page.setViewportSize({ width: 1280, height: 900 })
  await page.goto('/')
  await page.locator('#open-settings').click()
  await page.locator('#open-source-settings').click()
  await expect(page).toHaveURL(/#\/settings\/sources$/)
  await expect(page.locator('#source-monochrome-download')).toBeVisible()
  await page.locator('#open-source-diagnostics').click()
  // Monochrome is the first provider, so its card is selected by default.
  await expect(page.getByText('Проверка Cloudflare открывается поверх основного окна. Только скачивание FLAC.')).toBeVisible()
  await page.screenshot({ path: 'test-results/monochrome-card.png', fullPage: true })
})