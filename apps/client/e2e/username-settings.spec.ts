import { expect, test } from '@playwright/test'

for (const fixture of [
  { width: 1360, theme: 'dark', locale: 'en', error: 'This username is already taken.', success: 'Username updated.' },
  { width: 530, theme: 'light', locale: 'ru', error: 'Этот логин уже занят.', success: 'Имя пользователя изменено.' },
]) {
  test(`username settings ${fixture.locale} ${fixture.theme}`, async ({ page }, info) => {
    await page.setViewportSize({ width: fixture.width, height: 900 })
    await page.addInitScript(({ theme, locale }) => {
      localStorage.setItem('meowwave.theme', theme)
      localStorage.setItem('meowwave.locale', locale)
      Reflect.set(window, 'isTauri', true)
      let account = { id: 'fixture-user', username: 'Listener', status: 'active', role: 'user', version: 1 }
      Reflect.set(window, '__TAURI_INTERNALS__', {
        async invoke(name: string, args?: { username?: string, currentPassword?: string }) {
          if (name === 'native_runtime') return { platform: 'windows', version: '0.1.0' }
          if (name === 'auth_profile') return account
          if (name === 'auth_change_username') {
            if (args?.username === 'Existing') throw Object.assign(new Error('Name taken'), { code: 'AUTH_USERNAME_TAKEN' })
            if (args?.currentPassword !== 'synthetic account password') throw Object.assign(new Error('Wrong password'), { code: 'AUTH_INVALID_CREDENTIALS' })
            account = { ...account, username: args.username!, version: 2 }
            return account
          }
          if (name === 'auth_devices') return { items: [], current_device_id: 'fixture', next_cursor: null }
          if (name === 'followed_artists' || name === 'download_queue' || name.endsWith('_conflicts')) return []
          if (name === 'playlist_page' || name === 'catalog_page' || name === 'recommendations' || name === 'recommendation_cached') return { items: [], next_cursor: null }
          if (name === 'import_jobs') return { scope: 'fixture', jobs: [] }
          if (name === 'download_inventory_snapshot') return { revision: 'fixture', preview_total: 0, items: [] }
          if (name === 'audio_control') return { generation: 1, title: null, state: 'idle', position_ms: 0, can_seek: false, volume: 0.5 }
          return null
        },
        transformCallback() { return 0 },
      })
    }, fixture)
    await page.goto('/')
    await page.locator('#open-settings').click()
    await page.locator('#open-account-settings').click()
    await expect(page.locator('#auth-account')).toHaveText('Listener')
    await expect(page.locator('#sync-snapshot')).toHaveCount(0)
    await page.locator('#auth-edit-username').click()
    await expect(page.locator('#auth-save-username')).toBeDisabled()
    await page.locator('#auth-new-username').fill('Existing')
    await page.locator('#auth-current-password').fill('synthetic account password')
    await page.screenshot({ path: info.outputPath(`username-${fixture.locale}-editing.png`), fullPage: true })
    await page.locator('#auth-save-username').click()
    await expect(page.locator('#auth-username-form [role=alert]')).toContainText(fixture.error)
    await expect(page.locator('#auth-current-password')).toHaveValue('')
    await page.locator('#auth-new-username').fill('New Listener')
    await page.locator('#auth-current-password').fill('synthetic account password')
    await page.locator('#auth-save-username').click()
    await expect(page.locator('#auth-account')).toHaveText('New Listener')
    await expect(page.getByRole('status').filter({ hasText: fixture.success })).toBeVisible()
    await expect(page.locator('#auth-username-form')).toHaveCount(0)
    await page.screenshot({ path: info.outputPath(`username-${fixture.locale}-saved.png`), fullPage: true })
    expect(await page.locator('main').first().evaluate(el => el.scrollWidth <= el.clientWidth + 1)).toBe(true)
  })
}
