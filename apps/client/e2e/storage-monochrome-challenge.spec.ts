import { expect, test } from '@playwright/test'

test('Monochrome challenge is requested from the workspace without opening Downloads', async ({ page }, info) => {
  test.setTimeout(30_000)
  await page.setViewportSize({ width: 1440, height: 900 })
  let error = 'EXTERNAL_PROVIDER_AUTHENTICATION_REQUIRED'
  let requests = 0
  let queueReads = 0
  await page.exposeFunction('storageAuthError', () => { queueReads++; return error })
  await page.exposeFunction('storageAuthChallenge', () => { requests++ })
  await page.addInitScript(() => {
    localStorage.setItem('meowwave.locale', 'ru')
    const profile = { id: 'fixture', username: 'Listener', status: 'active', role: 'user', version: 1 }
    Reflect.set(window, 'isTauri', true)
    Reflect.set(window, '__TAURI_INTERNALS__', {
      async invoke(command: string) {
        if (command === 'native_runtime') return { platform: 'windows', version: '0.1' }
        if (command === 'auth_profile' || command === 'auth_connect') return profile
        if (command === 'download_queue') return [{
          operation_id: 'fixture-op', recording_id: 'fixture-recording', title: 'Synthetic track',
          phase: 'retry', error: await Reflect.get(window, 'storageAuthError')(),
        }]
        if (command === 'monochrome_authorize_storage') {
          await Reflect.get(window, 'storageAuthChallenge')()
          throw new Error('PROVIDER_AUTHENTICATION_REQUIRED')
        }
        if (command === 'followed_artists' || command === 'saved_albums') return []
        if (command === 'catalog_page' || command === 'playlist_page') return { items: [], next_cursor: null }
        if (command === 'download_inventory_snapshot') return { revision: 'one', items: [] }
        if (command === 'import_jobs') return { scope: 'fixture', jobs: [] }
        return null
      },
      transformCallback() { return 0 },
    })
  })
  await page.goto('/')
  if (await page.locator('#auth-username').isVisible()) {
    await page.locator('#auth-username').fill('Listener')
    await page.locator('#auth-password').fill('fixture')
    await page.locator('#auth-password').press('Enter')
  }
  await expect(page.locator('#open-downloads')).toBeVisible()
  await expect.poll(() => queueReads).toBeGreaterThan(0)
  expect(requests).toBe(0)
  error = 'MONOCHROME_AUTH_REQUIRED'
  await expect.poll(() => requests).toBe(1)
  await expect(page.locator('#downloads-panel')).toHaveCount(0)
  await page.locator('#open-downloads').click()
  await expect(page.locator('#download-queue-list')).toContainText('Monochrome требует авторизации.')
  await expect(page.getByRole('button', { name: 'Авторизовать Monochrome для Storage' })).toHaveCount(0)
  const before = queueReads
  await expect.poll(() => queueReads).toBeGreaterThan(before)
  expect(requests).toBe(1)
  await page.screenshot({ path: info.outputPath('monochrome-auth-status.png'), animations: 'disabled' })
})
