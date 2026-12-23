import { expect, test } from '@playwright/test'

for (const fixture of [
  { width: 390, height: 844, locale: 'ru', ready: 'Защищённое хранилище готово', scan: 'Сканировать QR-код', connect: 'Подключить', signedIn: 'Аккаунт подключён', signOut: 'Выйти' },
  { width: 320, height: 640, locale: 'en', ready: 'Protected credentials ready', scan: 'Scan QR code', connect: 'Connect', signedIn: 'Account connected', signOut: 'Sign out' },
]) {
  test(`Android native account contract and QR flow without desktop commands (${fixture.locale})`, async ({ page }, info) => {
    await page.setViewportSize({ width: fixture.width, height: fixture.height })
    await page.addInitScript(({ locale }) => {
      localStorage.setItem('meowwave.locale', locale)
      Reflect.set(window, 'androidCalls', [])
      Reflect.set(window, 'androidNativeFail', true)
      Reflect.set(window, 'isTauri', true)
      let polls = 0
      const pairing = { state: 'pairing', server_url: 'https://music.example.test/', device_name: 'Galaxy A51', code: null, expires_at: null }
      const account = { state: 'signed_in', username: 'Listener', server_url: pairing.server_url, account_id: 'account', server_id: 'server', device_id: 'device', offline: false, notice: null, must_change_password: false }
      Reflect.set(window, '__TAURI_INTERNALS__', {
        async invoke(name: string) {
          Reflect.get(window, 'androidCalls').push(name)
          if (Reflect.get(window, 'androidNativeFail')) throw new Error('unavailable')
          if (name === 'native_runtime') return { platform: 'android', architecture: 'aarch64', version: '0.1.0', capabilities: {} }
          if (name === 'android_auth_status' || name === 'android_auth_logout') return { state: 'signed_out' }
          if (name === 'android_auth_scan') return pairing
          if (name === 'android_auth_claim') return { ...pairing, code: '012345', expires_at: '2026-12-23T12:00:00Z' }
          if (name === 'android_sync_step') return { state: 'ready', recordings: 100, playlists: 3, likes: 42, pending: 0, conflicts: 0, staged: 0 }
          if (name === 'android_auth_poll') return ++polls === 1 ? { ...pairing, code: '012345' } : account
          throw new Error(`unimplemented ${name}`)
        },
      })
    }, fixture)
    await page.goto('/')
    await expect(page.getByRole('alert')).toBeVisible()
    await page.screenshot({ path: info.outputPath('android-account-runtime-error.png') })
    await page.evaluate(() => Reflect.set(window, 'androidNativeFail', false))
    await page.getByRole('button').click()
    await expect(page.getByText(fixture.ready, { exact: false })).toBeVisible()
    await expect(page.getByRole('button', { name: fixture.scan })).toBeVisible()
    await expect(page.getByRole('textbox')).toHaveCount(3)
    expect(await page.evaluate(() => Reflect.get(window, 'androidCalls'))).toEqual(['native_runtime', 'native_runtime', 'android_auth_status'])
    await expect.poll(() => page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true)
    await page.screenshot({ path: info.outputPath('android-account-login.png'), fullPage: true })
    await page.getByRole('button', { name: fixture.scan }).click()
    await expect(page.getByText('Galaxy A51')).toBeVisible()
    await expect(page.getByText('https://music.example.test/')).toBeVisible()
    expect(await page.evaluate(() => Reflect.get(window, 'androidCalls').at(-1))).toBe('android_auth_scan')
    await page.screenshot({ path: info.outputPath('android-account-verify.png'), fullPage: true })
    await page.getByRole('button', { name: fixture.connect, exact: true }).click()
    await expect(page.getByText('012345')).toBeVisible()
    await page.screenshot({ path: info.outputPath('android-account-code.png'), fullPage: true })
    await expect(page.getByText(fixture.signedIn, { exact: true })).toBeVisible({ timeout: 8000 })
    await expect(page.getByText('Listener', { exact: true })).toBeVisible()
    await expect(page.getByText('42', { exact: true })).toBeVisible()
    await page.screenshot({ path: info.outputPath('android-account-connected.png'), fullPage: true })
    await page.getByRole('button', { name: fixture.signOut }).click()
    await expect(page.getByRole('button', { name: fixture.scan })).toBeVisible()
    expect(await page.evaluate(() => Reflect.get(window, 'androidCalls'))).toEqual([
      'native_runtime', 'native_runtime', 'android_auth_status', 'android_auth_scan',
      'android_auth_claim', 'android_auth_poll', 'android_auth_poll', 'android_sync_step', 'android_auth_logout',
    ])
  })
}

test('Android manual login and expired QR show real error states and keep credentials out of local preferences', async ({ page }) => {
  await page.setViewportSize({ width: 390, height: 844 })
  await page.addInitScript(() => {
    localStorage.setItem('meowwave.locale', 'en')
    Reflect.set(window, 'isTauri', true)
    Reflect.set(window, '__TAURI_INTERNALS__', {
      async invoke(name: string, args?: Record<string, string>) {
        if (name === 'native_runtime') return { platform: 'android', architecture: 'aarch64', version: '0.1.0', capabilities: {} }
        if (name === 'android_auth_status') return { state: 'signed_out' }
        if (name === 'android_sync_step') return { state: 'ready', recordings: 100, playlists: 3, likes: 42, pending: 0, conflicts: 0, staged: 0 }
        if (name === 'android_auth_login') {
          if (args?.password === 'IncorrectPassword') throw new Error('AUTH_INVALID_CREDENTIALS')
          return { state: 'signed_in', username: 'Listener', server_url: args?.serverUrl, account_id: 'account', server_id: 'server', device_id: 'device', offline: false, notice: null, must_change_password: false }
        }
        if (name === 'android_auth_scan') return { state: 'pairing', server_url: 'https://music.example.test/', device_name: 'Galaxy A51', code: null, expires_at: null }
        if (name === 'android_auth_claim') throw new Error('PAIRING_UNAVAILABLE')
        throw new Error('unexpected invoke')
      },
    })
  })
  await page.goto('/')
  await page.getByRole('button', { name: 'Scan QR code' }).click()
  await page.getByRole('button', { name: 'Connect', exact: true }).click()
  await expect(page.getByRole('alert')).toContainText('QR code')
  await page.getByLabel('Server address').fill('https://music.example.test/')
  await page.getByLabel('Username').fill('Listener')
  await page.getByLabel('Password', { exact: true }).fill('IncorrectPassword')
  await page.getByRole('button', { name: 'Sign in', exact: true }).click()
  await expect(page.getByRole('alert')).toContainText("The username or password is incorrect.")
  await expect(page.getByLabel('Password', { exact: true })).toHaveValue('')
  await page.getByLabel('Password', { exact: true }).fill('CorrectPassword123')
  await page.getByRole('button', { name: 'Sign in', exact: true }).click()
  await expect(page.getByText('Account connected', { exact: true })).toBeVisible()
  expect(await page.evaluate(() => JSON.stringify(localStorage))).not.toContain('CorrectPassword123')
})
