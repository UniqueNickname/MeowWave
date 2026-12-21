import { expect, test } from '@playwright/test'

for (const { theme, locale, width, title, exhausted } of [
  { theme: 'dark', locale: 'en', width: 1360, title: 'My Wave', exhausted: 'No more suitable tracks for this session.' },
  { theme: 'light', locale: 'ru', width: 750, title: 'Моя волна', exhausted: 'Для этой сессии больше нет подходящих треков.' },
]) {
  test(`opens My Wave and handles exhaustion (${theme})`, async ({ page }, info) => {
    await page.addInitScript(({ theme, locale }) => {
      localStorage.setItem('meowwave.theme', theme)
      localStorage.setItem('meowwave.locale', locale)
      Reflect.set(window, 'isTauri', true)
      Reflect.set(window, '__TAURI_INTERNALS__', {
        async invoke(name: string, args?: Record<string, unknown>) {
          if (name === 'native_runtime') return { platform: 'windows', architecture: 'x86_64', version: '0.1.0' }
          if (name === 'auth_connect') return { id: 'fixture-user', username: 'Listener', role: 'user', status: 'active', version: 1 }
          if (name === 'followed_artists' || name === 'download_queue') return []
          if (name === 'playlist_page' || name === 'catalog_page') return { items: [], next_cursor: null }
          if (name === 'import_jobs') return { scope: 'fixture', jobs: [] }
          if (name === 'download_inventory_snapshot') return { revision: 'fixture', preview_total: 0, items: [] }
          if (name === 'audio_control') return { generation: 1, title: null, state: 'idle', position_ms: 0, can_seek: false, volume: 0.5 }
          if (name === 'recommendations' || name === 'recommendation_cached') {
            const action = args?.action as { operation?: string }
            if (action.operation === 'start_wave') {
              await new Promise<void>(resolve => Reflect.set(window, 'completeFixtureWave', resolve))
              return { id: '00000000-0000-4000-8000-000000000001', revision: 1, state: 'exhausted', items: [] }
            }
            return { items: [], has_more: false }
          }
          return null
        },
        transformCallback() { return 0 },
      })
    }, { theme, locale })
    await page.setViewportSize({ width, height: 920 })
    await page.goto('/')
    await page.locator('#auth-username').fill('Listener')
    await page.locator('#auth-password').fill('synthetic fixture')
    await page.locator('#auth-password').press('Enter')
    const launch = page.getByRole('button', { name: title, exact: true })
    await expect(launch).toBeVisible()
    await launch.focus()
    await page.keyboard.press('Enter')
    await expect(page).toHaveURL(/wave$/)
    await expect(page.getByRole('heading', { name: title, exact: true })).toBeVisible()
    await expect(page.locator('[aria-busy=true]')).not.toHaveCount(0)
    await page.screenshot({ path: info.outputPath(`wave-loading-${theme}.png`) })
    await page.evaluate(() => Reflect.get(window, 'completeFixtureWave')())
    await expect(page.getByText(exhausted)).toBeVisible()
    await page.screenshot({ path: info.outputPath(`wave-ended-${theme}.png`) })
  })
}
