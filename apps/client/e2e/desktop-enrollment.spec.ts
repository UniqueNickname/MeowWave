import { expect, test } from '@playwright/test'

for (const fixture of [
  { locale: 'ru', height: 900, width: 1360, heading: 'Доверить компьютер', recovery: 'Одноразовый код для компьютера', personal: 'Открыт личный сеанс.' },
  { locale: 'en', height: 780, width: 750, heading: 'Trust this computer', recovery: 'One-time desktop enrollment code', personal: 'This is a personal session.' },
]) {
  test(`desktop enrollment is optional, local UI respects server authorization (${fixture.locale})`, async ({ page }, info) => {
    await page.setViewportSize({ width: fixture.width, height: fixture.height })
    await page.addInitScript(({ locale }) => {
      localStorage.setItem('meowwave.theme', 'dark')
      localStorage.setItem('meowwave.locale', locale)
      Reflect.set(window, 'isTauri', true)
      let account: { id: string; username: string; role: string; status: string; version: number; desktop_authorized: boolean } | null = null
      Reflect.set(window, 'desktopEnrollmentSubmit', null)
      Reflect.set(window, '__TAURI_INTERNALS__', {
        async invoke(name: string, args?: { input?: { serverUrl: string; username: string; password: string; desktopEnrollment?: string } }) {
          if (name === 'native_runtime') return { platform: 'windows', version: '0.1.0', capabilities: { playback: true, secure_credentials: true, downloads: true } }
          if (name === 'auth_profile') return account
          if (name === 'auth_connect') {
            Reflect.set(window, 'desktopEnrollmentSubmit', args?.input?.desktopEnrollment ?? null)
            account = { id: 'fixture-user', username: 'Owner', role: 'admin', status: 'active', version: 1, desktop_authorized: !!args?.input?.desktopEnrollment }
            return account
          }
          if (name === 'auth_logout') { account = null; return null }
          if (name === 'auth_devices') return { items: [], current_device_id: 'fixture', next_cursor: null }
          if (name === 'followed_artists' || name === 'download_queue' || name.endsWith('_conflicts')) return []
          if (name === 'playlist_page' || name === 'catalog_page' || name === 'recommendation_cached') return { items: [], next_cursor: null }
          if (name === 'import_jobs') return { scope: 'fixture', jobs: [] }
          if (name === 'download_inventory_snapshot') return { revision: 'fixture', preview_total: 0, items: [] }
          if (name === 'audio_control') return { generation: 1, title: null, state: 'idle', position_ms: 0, can_seek: false, volume: 0.5 }
          return null
        },
        transformCallback() { return 0 },
      })
    }, fixture)
    await page.goto('/')
    const toggle = page.locator('#auth-desktop-toggle')
    await expect(toggle).toHaveText(fixture.heading)
    await expect(page.locator('#auth-desktop-enrollment')).toBeHidden()
    await page.screenshot({ path: info.outputPath('desktop-login-collapsed.png'), fullPage: true })
    await toggle.click()
    await expect(page.locator('#auth-desktop-enrollment')).toBeVisible()
    await expect(page.getByText(fixture.recovery, { exact: true })).toBeVisible()
    await page.screenshot({ path: info.outputPath('desktop-login-recovery.png'), fullPage: true })
    await page.locator('#auth-desktop-enrollment').fill('A'.repeat(43))
    await page.locator('#auth-username').fill('Owner')
    await page.locator('#auth-password').fill('synthetic account password')
    await page.locator('button[type=submit]').click()
    await expect(page.locator('#open-settings')).toBeVisible()
    expect(await page.evaluate(() => Reflect.get(window, 'desktopEnrollmentSubmit'))).toBe('A'.repeat(43))
    await page.locator('#open-settings').click()
    await expect(page.locator('#open-ai-settings')).toBeVisible()
  })
}

test('an untrusted Windows admin cannot open administrative pages', async ({ page }) => {
  await page.addInitScript(() => {
    localStorage.setItem('meowwave.locale', 'en')
    Reflect.set(window, 'isTauri', true)
    const account = { id: 'fixture-user', username: 'Owner', role: 'admin', status: 'active', version: 1, desktop_authorized: false }
    Reflect.set(window, '__TAURI_INTERNALS__', {
      async invoke(name: string) {
        if (name === 'native_runtime') return { platform: 'windows', version: '0.1.0', capabilities: { playback: true, secure_credentials: true, downloads: true } }
        if (name === 'auth_profile') return account
        if (name === 'auth_devices') return { items: [], current_device_id: 'fixture', next_cursor: null }
        if (name === 'followed_artists' || name === 'download_queue' || name.endsWith('_conflicts')) return []
        if (name === 'playlist_page' || name === 'catalog_page' || name === 'recommendation_cached') return { items: [], next_cursor: null }
        if (name === 'import_jobs') return { scope: 'fixture', jobs: [] }
        if (name === 'download_inventory_snapshot') return { revision: 'fixture', preview_total: 0, items: [] }
        if (name === 'audio_control') return { generation: 1, title: null, state: 'idle', position_ms: 0, can_seek: false, volume: 0.5 }
        return null
      },
      transformCallback() { return 0 },
    })
  })
  await page.goto('/')
  await page.locator('#open-settings').click()
  await expect(page.locator('#open-ai-settings')).toHaveCount(0)
  await page.evaluate(() => { location.hash = '/settings/ai' })
  await expect(page).toHaveURL(/#\/settings$/)
  await page.evaluate(() => { location.hash = '/settings/account' })
  await expect(page.getByText('This is a personal session.', { exact: false })).toBeVisible()
})
