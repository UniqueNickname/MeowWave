import { expect, test } from '@playwright/test'

for (const scenario of [
  { username: 'D', width: 1866 },
  { username: 'Dazai', width: 1866 },
  { username: 'LongNicknameForWidthRegression', width: 1280 },
]) {
  test(`desktop account fits ${scenario.username} at ${scenario.width}px`, async ({ page }, info) => {
    await page.setViewportSize({ width: scenario.width, height: 900 })
    await page.addInitScript(({ username }) => {
      localStorage.setItem('meowwave.locale', 'en')
      localStorage.setItem('meowwave.theme', 'dark')
      Reflect.set(window, 'isTauri', true)
      Reflect.set(window, '__TAURI_INTERNALS__', {
        async invoke(name: string) {
          if (name === 'native_runtime') return { platform: 'windows', version: '0.1' }
          if (name === 'auth_profile' || name === 'auth_connect') return { id: 'fixture', username, role: 'user', status: 'active', version: 1 }
          if (name === 'playlist_page' || name === 'catalog_page') return { items: [], next_cursor: null }
          if (name === 'download_inventory_snapshot') return { revision: 'fixture', items: [] }
          if (name === 'followed_artists' || name === 'download_queue' || name === 'saved_albums') return []
          if (name === 'import_jobs') return { scope: 'fixture', jobs: [] }
          if (name === 'recommendations' || name === 'recommendation_cached') return { items: [], has_more: false }
          return null
        },
        transformCallback() { return 0 },
      })
    }, scenario)
    await page.goto('/')
    const settings = page.locator('#open-settings')
    const account = page.locator('#open-account')
    const navigation = page.getByRole('navigation', { name: 'App sections' })
    await expect(account).toContainText(scenario.username)
    await page.evaluate(() => document.fonts.ready)
    const nav = (await navigation.boundingBox())!
    const gear = (await settings.boundingBox())!
    const profile = (await account.boundingBox())!
    const search = (await page.locator('#catalog-search').boundingBox())!
    await navigation.screenshot({ path: info.outputPath('account.png') })
    expect(gear.x - nav.x).toBeCloseTo(8, 0)
    expect(nav.x + nav.width - profile.x - profile.width).toBeCloseTo(8, 0)
    expect(profile.x).toBeGreaterThan(gear.x + gear.width)
    expect(nav.x).toBeGreaterThanOrEqual(search.x + search.width)
    expect(nav.width).toBeLessThan(300)
    await account.click()
    await expect(page.getByRole('menu', { name: 'Account' })).toBeVisible()
    await expect(page.getByRole('menuitem', { name: 'Settings' })).toBeVisible()
    await page.keyboard.press('Escape')
    await expect(account).toBeFocused()
  })
}
