import { expect, test } from '@playwright/test'

const fixturePayload = JSON.stringify({ version: 1, server_url: 'https://music.example.test/', server_id: 'a0a9c5e0-10a2-4c7e-8b09-9da7428efc01', challenge: 'A'.repeat(43) })

for (const fixture of [
  { locale: 'ru', width: 1360, title: 'Добавить устройство', code: 'Коды совпадают', success: 'Устройство подключено к вашему аккаунту.' },
  { locale: 'en', width: 750, title: 'Add device', code: 'The codes match', success: 'The device is connected to your account.' },
]) {
  test(`pair a phone with explicit matching-code approval (${fixture.locale})`, async ({ page }, info) => {
    await page.setViewportSize({ width: fixture.width, height: 900 })
    await page.addInitScript(({ locale, payload }) => {
      localStorage.setItem('meowwave.theme', 'dark')
      localStorage.setItem('meowwave.locale', locale)
      Reflect.set(window, 'isTauri', true)
      let phase = 'pending'
      let created = 0
      let cancellations = 0
      let rootUrl = ''
      let code: string | null = null
      const expiresAt = new Date(Date.now() + 120_000).toISOString()
      Reflect.set(window, 'pairPhase', (value: string) => { phase = value })
      Reflect.set(window, 'pairCalls', () => ({ created, cancellations, rootUrl, code }))
      Reflect.set(window, '__TAURI_INTERNALS__', {
        async invoke(name: string, args?: { phoneUrl?: string; pairingId?: string; code?: string }) {
          if (name === 'native_runtime') return { platform: 'windows', version: '0.1.0', capabilities: { playback: true, secure_credentials: true, downloads: true } }
          if (name === 'auth_profile') return { id: 'fixture-user', username: 'Owner', role: 'admin', status: 'active', version: 1, desktop_authorized: true, desktop_proof_ready: true }
          if (name === 'auth_devices') return { items: phase === 'consumed' ? [{ id: 'phone', name: 'Galaxy A51', platform: 'android', last_seen_at: expiresAt }] : [], current_device_id: 'fixture', next_cursor: null }
          if (name === 'auth_pairing_create') { created++; rootUrl = args?.phoneUrl ?? ''; phase = 'pending'; return { id: 'pairing-1', qr_payload: payload, expires_at: expiresAt } }
          if (name === 'auth_pairing_status') return { state: phase, expires_at: expiresAt, device_name: phase === 'pending' ? null : 'Galaxy A51', code: phase === 'pending' ? null : '023456' }
          if (name === 'auth_pairing_approve') { code = args?.code ?? null; phase = 'approved'; return { state: phase, expires_at: expiresAt, device_name: 'Galaxy A51', code } }
          if (name === 'auth_pairing_cancel') { cancellations++; phase = 'cancelled'; return null }
          if (name === 'followed_artists' || name === 'download_queue' || name.endsWith('_conflicts')) return []
          if (name === 'playlist_page' || name === 'catalog_page' || name === 'recommendation_cached') return { items: [], next_cursor: null }
          if (name === 'import_jobs') return { scope: 'fixture', jobs: [] }
          if (name === 'download_inventory_snapshot') return { revision: 'fixture', preview_total: 0, items: [] }
          if (name === 'audio_control') return { generation: 1, title: null, state: 'idle', position_ms: 0, can_seek: false, volume: 0.5 }
          return null
        },
        transformCallback() { return 0 },
      })
    }, { locale: fixture.locale, payload: fixturePayload })
    await page.goto('/')
    await page.locator('#open-settings').click()
    await page.locator('#open-account-settings').click()
    await page.locator('#device-add').click()
    await expect(page.getByRole('dialog')).toBeVisible()
    await expect(page.getByRole('dialog').getByRole('heading', { name: fixture.title })).toBeVisible()
    await expect(page.locator('#device-pair-create')).toBeDisabled()
    await page.locator('#device-pair-url').fill('https://music.example.test/')
    await page.locator('#device-pair-create').click()
    const qr = page.getByRole('dialog').getByRole('img')
    await expect(qr).toBeVisible()
    await qr.screenshot({ path: info.outputPath('pairing-qr.png') })
    await page.screenshot({ path: info.outputPath('pairing-pending.png'), fullPage: true })
    expect(await page.evaluate(() => (Reflect.get(window, 'pairCalls')()).rootUrl)).toBe('https://music.example.test/')
    await expect(page.locator('#device-pair-approve')).toHaveCount(0)
    await page.evaluate(() => Reflect.get(window, 'pairPhase')('claimed'))
    await expect(page.getByText('023456', { exact: true })).toBeVisible()
    await expect(page.getByText('Galaxy A51', { exact: true })).toBeVisible()
    await page.screenshot({ path: info.outputPath('pairing-claimed.png'), fullPage: true })
    await expect(page.locator('#device-pair-approve')).toHaveText(fixture.code)
    await page.locator('#device-pair-approve').click()
    expect(await page.evaluate(() => (Reflect.get(window, 'pairCalls')()).code)).toBe('023456')
    await page.evaluate(() => Reflect.get(window, 'pairPhase')('consumed'))
    await expect(page.getByText(fixture.success)).toBeVisible()
    await expect(page.getByRole('dialog').getByRole('img')).toHaveCount(0)
    await page.getByRole('dialog').getByRole('button').last().click()
    await expect(page.getByRole('dialog')).toHaveCount(0)
    await expect(page.getByText('Galaxy A51', { exact: true })).toBeVisible()
    expect(await page.evaluate(() => (Reflect.get(window, 'pairCalls')()).cancellations)).toBe(0)
    // Closing a newly issued QR before approval cancels it rather than leaving a live code.
    await page.locator('#device-add').click()
    await page.locator('#device-pair-url').fill('https://music.example.test/')
    await page.locator('#device-pair-create').click()
    await expect(page.getByRole('dialog').getByRole('img')).toBeVisible()
    await page.getByRole('dialog').getByRole('button').last().click()
    await expect(page.getByRole('dialog')).toHaveCount(0)
    expect(await page.evaluate(() => (Reflect.get(window, 'pairCalls')()).cancellations)).toBe(1)
  })
}
