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
      Reflect.set(window,'androidPersonalReads',[])
      Reflect.set(window, 'androidNativeFail', true)
      Reflect.set(window, 'isTauri', true)
      let polls = 0
      const pairing = { state: 'pairing', server_url: 'https://music.example.test/', device_name: 'Galaxy A51', code: null, expires_at: null }
      const account = { state: 'signed_in', username: 'Listener', server_url: pairing.server_url, account_id: 'account', server_id: 'server', device_id: 'device', offline: false, notice: null, must_change_password: false }
      Reflect.set(window, '__TAURI_INTERNALS__', {
        async invoke(name: string, args?: {request?: {action:string}}) {
          Reflect.get(window, 'androidCalls').push(name)
          if (Reflect.get(window, 'androidNativeFail')) throw new Error('unavailable')
          if (name === 'native_runtime') return { platform: 'android', architecture: 'aarch64', version: '0.1.0', capabilities: {} }
          if (name === 'android_auth_status' || name === 'android_auth_logout') return { state: 'signed_out' }
          if (name === 'android_auth_scan') return pairing
          if (name === 'android_auth_claim') return { ...pairing, code: '012345', expires_at: '2026-12-23T12:00:00Z' }
          if (name === 'android_download_control') return { items: [], settings: { auto_liked: false, wifi_only: true, auto_cleanup: true, quota_bytes: 5368709120 }, ready_count: 0, saved_bytes: 0, total: 0, next_offset: null }
        if (name === 'android_playback_snapshot') return { loaded: true, queue_id: 'empty', revision: 0, sequence: 0, size: 0, current: null, position_ms: 0, duration_ms: 0, playing: false, play_when_ready: false, buffering: false, shuffle: false, repeat: 0, error: null, items: [], next_offset: null }
        if (name === 'android_sync_collection_page') return { items: [], next_offset: null }
        if (name === 'android_sync_catalog_page') return { items: [], next_key: null }
        if (name === 'android_sync_playlist_list') return { items: [], next_offset: null }
        if (name === 'android_auth_devices') return { current_device_id: 'device', items: [], next_cursor: null }
          if(name==='android_personal'){Reflect.get(window,'androidPersonalReads').push(args?.request?.action);return {items:[],has_more:false}}
          if (name === 'android_sync_status') return { state: 'ready', recordings: 100, playlists: 3, likes: 42, pending: 0, conflicts: 0, staged: 0 }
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
    await page.getByRole('button', { name: fixture.locale === 'ru' ? 'Настройки' : 'Settings', exact: true }).click({ timeout: 8000 })
    await expect(page.getByRole('heading', { name: fixture.locale === 'ru' ? 'Настройки' : 'Settings', exact: true })).toBeVisible()
    await page.getByRole('button', { name: fixture.locale === 'ru' ? /Настройки аккаунта/ : /Account settings/ }).click()
    await expect(page.getByText(fixture.signedIn, { exact: true })).toBeVisible()
    await expect(page.getByText('Listener', { exact: true })).toBeVisible()
    await expect(page.getByText('42', { exact: true })).toBeVisible()
    await page.screenshot({ path: info.outputPath('android-account-connected.png'), fullPage: true })
    await page.getByRole('button', { name: fixture.signOut }).click()
    await expect(page.getByRole('button', { name: fixture.scan })).toBeVisible()
    expect(await page.evaluate(() => Reflect.get(window, 'androidCalls').filter((name: string) => !['android_playback_snapshot', 'android_sync_collection_page', 'android_sync_catalog_page', 'android_download_control', 'android_sync_playlist_list', 'android_personal'].includes(name)))).toEqual([
      'native_runtime', 'native_runtime', 'android_auth_status', 'android_auth_scan',
      'android_auth_claim', 'android_auth_poll', 'android_auth_poll', 'android_sync_status', 'android_auth_devices', 'android_auth_logout',
    ])
    expect(await page.evaluate(()=>Reflect.get(window,'androidPersonalReads').every((action:string)=>['collections','stations','items','history','stats'].includes(action)))).toBe(true)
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
        if (name === 'android_download_control') return { items: [], settings: { auto_liked: false, wifi_only: true, auto_cleanup: true, quota_bytes: 5368709120 }, ready_count: 0, saved_bytes: 0, total: 0, next_offset: null }
        if (name === 'android_playback_snapshot') return { loaded: true, queue_id: 'empty', revision: 0, sequence: 0, size: 0, current: null, position_ms: 0, duration_ms: 0, playing: false, play_when_ready: false, buffering: false, shuffle: false, repeat: 0, error: null, items: [], next_offset: null }
        if (name === 'android_sync_collection_page') return { items: [], next_offset: null }
        if (name === 'android_sync_catalog_page') return { items: [], next_key: null }
        if (name === 'android_sync_playlist_list') return { items: [], next_offset: null }
        if (name === 'android_auth_devices') return { current_device_id: 'device', items: [], next_cursor: null }
          if (name === 'android_sync_status') return { state: 'ready', recordings: 100, playlists: 3, likes: 42, pending: 0, conflicts: 0, staged: 0 }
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
  await page.getByRole('button', { name: 'Settings', exact: true }).click()
  await page.getByRole('button', { name: /Account settings/ }).click()
  await expect(page.getByText('Account connected', { exact: true })).toBeVisible()
  expect(await page.evaluate(() => JSON.stringify(localStorage))).not.toContain('CorrectPassword123')
})

test('Android account can change the address of the same server and revoke another device explicitly', async ({ page }, info) => {
  await page.setViewportSize({ width: 390, height: 844 })
  await page.addInitScript(() => {
    localStorage.setItem('meowwave.locale', 'en')
    Reflect.set(window, 'isTauri', true)
    Reflect.set(window, 'settingsCalls', [])
    const profile = { state: 'signed_in', username: 'Listener', server_url: 'https://old.example.test/', account_id: 'account', server_id: 'server', device_id: 'phone', offline: false, notice: null, must_change_password: false }
    let revoked = false
    Reflect.set(window, '__TAURI_INTERNALS__', {
      async invoke(name: string, args?: Record<string, string>) {
        Reflect.get(window, 'settingsCalls').push({ name, args })
        if (name === 'native_runtime') return { platform: 'android', architecture: 'aarch64', version: '0.1.0', capabilities: {} }
        if (name === 'android_auth_status') return profile
        if (name === 'android_download_control') return { items: [], settings: { auto_liked: false, wifi_only: true, auto_cleanup: true, quota_bytes: 5368709120 }, ready_count: 0, saved_bytes: 0, total: 0, next_offset: null }
        if (name === 'android_playback_snapshot') return { loaded: true, queue_id: 'empty', revision: 0, sequence: 0, size: 0, current: null, position_ms: 0, duration_ms: 0, playing: false, play_when_ready: false, buffering: false, shuffle: false, repeat: 0, error: null, items: [], next_offset: null }
        if (name === 'android_sync_collection_page') return { items: [], next_offset: null }
        if (name === 'android_sync_catalog_page') return { items: [], next_key: null }
        if (name === 'android_sync_playlist_list') return { items: [], next_offset: null }
          if (name === 'android_sync_status') return { state: 'ready', recordings: 100, playlists: 3, likes: 42, pending: 0, conflicts: 0, staged: 0 }
        if (name === 'android_auth_change_server') return { ...profile, server_url: args?.serverUrl }
        if (name === 'android_auth_devices') return { current_device_id: 'phone', next_cursor: null, items: [
          { id: 'phone', name: 'Galaxy A51', platform: 'android', last_seen_at: '2026-12-23', revoked_at: null },
          { id: 'desktop', name: 'Desktop', platform: 'windows', last_seen_at: '2026-12-23', revoked_at: revoked ? '2026-12-23' : null },
        ] }
        if (name === 'android_auth_revoke_device') {
          if (args?.deviceId !== 'desktop') throw new Error('wrong device')
          revoked = true
          return null
        }
        throw new Error(`unexpected invoke ${name}`)
      },
    })
  })
  await page.goto('/')
  await page.getByRole('button', { name: 'Settings', exact: true }).click()
  await page.getByRole('button', { name: /Account settings/ }).click()
  await expect(page.getByText('Local library updated.', { exact: true })).toBeVisible()
  await page.locator('summary').filter({ hasText: 'Change server address' }).click()
  await page.getByLabel('Server address').fill('https://new.example.test/')
  await page.screenshot({path:info.outputPath('android-change-server.png'),fullPage:true})
  await page.getByLabel('Password', { exact: true }).fill('ExplicitPassphrase123')
  await page.getByRole('button', { name: 'Change server address', exact: true }).click()
  await expect(page.getByText('https://new.example.test/', { exact: true })).toBeVisible()
  expect(await page.evaluate(() => JSON.stringify(localStorage))).not.toContain('ExplicitPassphrase123')
  await page.getByRole('button', { name: 'Show devices' }).click()
  await expect(page.getByText('Galaxy A51')).toBeVisible()
  await expect(page.getByText('Current device', { exact: false })).toBeVisible()
  await page.getByRole('button', { name: 'Revoke access', exact: true }).click()
  expect(await page.evaluate(() => Reflect.get(window, 'settingsCalls').some((call: { name: string }) => call.name === 'android_auth_revoke_device'))).toBe(false)
  await expect(page.getByText('Revoke access for Desktop?', { exact: true })).toBeVisible()
  await page.screenshot({path:info.outputPath('android-revoke-device.png'),fullPage:true})
  await page.getByRole('button', { name: 'Revoke access', exact: true }).click()
  await expect(page.getByText('Access revoked', { exact: false })).toBeVisible()
})

test('Android conflicts only retry after confirmation and use native queue status', async ({ page }, info) => {
  await page.setViewportSize({ width: 390, height: 844 })
  await page.addInitScript(() => {
    localStorage.setItem('meowwave.locale', 'en')
    Reflect.set(window, 'isTauri', true)
    Reflect.set(window, 'conflictCalls', [])
    let resolved = false
    Reflect.set(window, '__TAURI_INTERNALS__', {
      async invoke(name: string, args?: Record<string, string>) {
        Reflect.get(window, 'conflictCalls').push({ name, args })
        if (name === 'native_runtime') return { platform: 'android', architecture: 'aarch64', version: '0.1.0', capabilities: {} }
        if (name === 'android_auth_status') return { state: 'signed_in', username: 'Listener', server_url: 'https://music.example.test/', account_id: 'a', server_id: 's', device_id: 'd', offline: false, notice: null, must_change_password: false }
        if (name === 'android_download_control') return { items: [], settings: { auto_liked: false, wifi_only: true, auto_cleanup: true, quota_bytes: 5368709120 }, ready_count: 0, saved_bytes: 0, total: 0, next_offset: null }
        if (name === 'android_playback_snapshot') return { loaded: true, queue_id: 'empty', revision: 0, sequence: 0, size: 0, current: null, position_ms: 0, duration_ms: 0, playing: false, play_when_ready: false, buffering: false, shuffle: false, repeat: 0, error: null, items: [], next_offset: null }
        if (name === 'android_sync_collection_page') return { items: [], next_offset: null }
        if (name === 'android_sync_catalog_page') return { items: [], next_key: null }
        if (name === 'android_sync_playlist_list') return { items: [], next_offset: null }
        if (name === 'android_auth_devices') return { current_device_id: 'd', items: [], next_cursor: null }
          if (name === 'android_sync_status') return { state: 'ready', recordings: 100, playlists: 3, likes: 42, pending: 0, conflicts: resolved ? 0 : 1, staged: 0 }
        if (name === 'android_sync_conflicts') return { items: resolved ? [] : [{
          kind: 'playlist_create', stream: 'playlist:old', entity_id: 'old', operation: { op_id: 'op', payload: { title: 'Draft' } }, receipt: { status: 'conflict', code: 'SYNC_CONFLICT' },
        }] }
        if (name === 'android_sync_retry_conflict') { resolved = true; return { state: 'ready', conflicts: 0 } }
        if (name === 'android_sync_wake') return null
        throw new Error(`unexpected invoke ${name}`)
      },
    })
  })
  await page.goto('/')
  await page.getByRole('button', { name: 'Settings', exact: true }).click()
  await page.getByRole('button', { name: /Account settings/ }).click()
  await page.getByText('Sync conflicts', { exact: true }).click()
  await page.getByRole('button', { name: 'Review changes' }).click()
  await expect(page.getByText('Draft', { exact: true })).toBeVisible()
  await page.getByRole('button', { name: 'Retry as new playlist' }).click()
  await expect(page.getByText('The existing playlist will not be changed.', { exact: false })).toBeVisible()
  await page.screenshot({path:info.outputPath('android-conflict-retry.png'),fullPage:true})
  expect(await page.evaluate(() => Reflect.get(window, 'conflictCalls').some((call: { name: string }) => call.name === 'android_sync_retry_conflict'))).toBe(false)
  await page.getByRole('button', { name: 'Retry', exact: true }).click()
  await expect(page.getByText('Sync conflicts', { exact: true })).toHaveCount(0)
  const calls = await page.evaluate(() => Reflect.get(window, 'conflictCalls'))
  expect(calls.find((call: { name: string }) => call.name === 'android_sync_retry_conflict').args).toEqual({ stream: 'playlist', entityId: 'old' })
})
