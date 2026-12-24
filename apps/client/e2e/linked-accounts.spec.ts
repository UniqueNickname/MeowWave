import { expect, test } from '@playwright/test'

const variants = [
  { locale: 'ru', width: 1360, settings: 'Настройки аккаунта', yandex: 'Войти через Яндекс', youtube: 'Войти через YouTube', confirmed: 'Канал подтверждён', connected: 'Аккаунт подключён', cancel: 'Отменить вход' },
  { locale: 'en', width: 850, settings: 'Account settings', yandex: 'Sign in with Yandex', youtube: 'Sign in with YouTube', confirmed: 'Channel verified', connected: 'Account connected', cancel: 'Cancel sign-in' },
] as const

for (const variant of variants) {
  test(`linked accounts live in account settings (${variant.locale})`, async ({ page }, info) => {
    test.setTimeout(30000)
    await page.setViewportSize({ width: variant.width, height: 900 })
    await page.addInitScript((locale) => {
      localStorage.setItem('meowwave.locale', locale)
      Reflect.set(window, 'isTauri', true)
      let yandex: string | null = null
      let youtube: { id: string; title: string } | null = null
      let oauthResolve: ((value: { channel: typeof youtube }) => void) | undefined
      const calls: string[] = []
      Reflect.set(window, 'linkedCalls', calls)
      Reflect.set(window, 'approveYoutubeIdentity', () => {
        youtube = { id: 'UC1234567890123456789012', title: 'Fixture verified channel' }
        oauthResolve?.({ channel: youtube })
      })
      Reflect.set(window, '__TAURI_INTERNALS__', {
        async invoke(name: string, args?: { action?: { kind: string } }) {
          if (name === 'native_runtime') return { platform: 'windows', architecture: 'x86_64', version: '0.1.0' }
          if (name === 'auth_connect' || name === 'auth_profile') return { id: 'fixture-user', username: 'Listener', role: 'user', status: 'active', version: 1 }
          if (name === 'playlist_page' || name === 'catalog_page') return { items: [], next_cursor: null }
          if (name === 'import_jobs') return { scope: 'fixture', jobs: [] }
          if (name === 'followed_artists' || name === 'download_queue') return []
          if (name === 'download_inventory_snapshot') return { revision: 'fixture', items: [] }
          if (name === 'auth_devices') return { items: [], current_device_id: 'fixture-device', next_cursor: null }
          if (name === 'playlist_removal_conflicts' || name === 'playlist_creation_conflicts' || name === 'playlist_rename_conflicts' || name === 'like_conflicts') return []
          if (name === 'yandex_music') {
            calls.push(`yandex:${args?.action?.kind}`)
            if (args?.action?.kind === 'status') return { login: yandex, device_login: true, remember_supported: true, open_browser_supported: true }
            if (args?.action?.kind === 'start') return { user_code: 'ABCD-TEST', expires_in: 90, interval: 1 }
            if (args?.action?.kind === 'poll') { yandex = 'Fixture Yandex'; return { login: yandex } }
            if (args?.action?.kind === 'collections') return { collections: [{ id: '123', title: 'Personal fixture playlist', count: 2 }] }
            if (args?.action?.kind === 'disconnect') yandex = null
          }
          if (name === 'youtube_account') {
            calls.push(`youtube:${args?.action?.kind}`)
            if (args?.action?.kind === 'status') return { supported: true, configured: true, channel: youtube }
            if (args?.action?.kind === 'connect') return new Promise(resolve => { oauthResolve = resolve })
            if (args?.action?.kind === 'cancel') { oauthResolve?.({ channel: null }); oauthResolve = undefined }
            if (args?.action?.kind === 'disconnect') youtube = null
          }
          return null
        },
      })
    }, variant.locale)
    await page.goto('/#/settings/transfer')
    const link = page.locator('#import-yandex-account-settings')
    await expect(link).toHaveText(variant.settings)
    await expect(page.locator('#import-yandex-token')).toHaveCount(0)
    await expect(page.getByRole('button', { name: variant.yandex, exact: true })).toHaveCount(0)
    await link.click()
    await expect(page).toHaveURL(/#\/settings\/account/)
    await page.getByRole('button', { name: variant.yandex, exact: true }).click()
    await expect(page.getByText('ABCD-TEST', { exact: true })).toBeVisible()
    await expect(page.getByText('Fixture Yandex', { exact: true })).toBeVisible()
    await expect(page.getByText(variant.connected, { exact: true })).toBeVisible()
    await page.locator('#account-youtube-connect').click()
    await expect(page.locator('#account-youtube-cancel')).toBeVisible()
    await page.locator('#account-youtube-cancel').click()
    await expect(page.locator('#account-youtube-connect')).toBeEnabled()
    await page.locator('#account-youtube-connect').click()
    await page.waitForFunction(() => Reflect.get(window, 'linkedCalls').filter((x: string) => x === 'youtube:connect').length === 2)
    await page.evaluate(() => Reflect.get(window, 'approveYoutubeIdentity')())
    await expect(page.getByText('Fixture verified channel', { exact: true })).toBeVisible()
    await expect(page.getByText(variant.confirmed, { exact: true })).toBeVisible()
    await page.screenshot({ path: info.outputPath('linked-accounts.png') })
    await page.goBack()
    await expect(page.getByText('Personal fixture playlist', { exact: true })).toBeVisible()
    await expect(link).toHaveCount(0)
    await expect(page.getByRole('button', { name: variant.yandex, exact: true })).toHaveCount(0)
    await page.goForward()
    await expect(page.getByText('Fixture verified channel', { exact: true })).toBeVisible()
    await page.locator('#account-youtube-disconnect').click()
    await expect(page.locator('#account-youtube-connect')).toBeVisible()
    const yandexPanel = page.getByRole('region', { name: variant.locale === 'ru' ? 'Яндекс Музыка' : 'Yandex Music', exact: true })
    await yandexPanel.getByRole('button', { name: variant.locale === 'ru' ? 'Отвязать аккаунт' : 'Disconnect', exact: true }).click()
    await page.goBack()
    await expect(link).toBeVisible()
  })
}
