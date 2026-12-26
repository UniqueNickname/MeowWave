import { Buffer } from 'node:buffer'
import { expect, test } from '@playwright/test'

test('Android general settings persist only a validated local wallpaper and restore default', async ({ page }, info) => {
  await page.setViewportSize({ width: 390, height: 844 })
  await page.addInitScript(() => {
    localStorage.setItem('meowwave.locale', 'en')
    Reflect.set(window, 'isTauri', true)
    Reflect.set(window, '__TAURI_INTERNALS__', {
      async invoke(name: string) {
        if (name === 'native_runtime') return { platform: 'android', architecture: 'aarch64', version: '0.1.0', capabilities: {} }
        if (name === 'android_auth_status') return { state: 'signed_in', username: 'Listener', server_url: 'https://music.example.test/', account_id: 'a', server_id: 's', device_id: 'd', offline: false, notice: null, must_change_password: false }
        if (name === 'android_sync_status' || name === 'android_sync_wake') return { state: 'ready', recordings: 0, playlists: 0, likes: 0, pending: 0, conflicts: 0, staged: 0 }
        if (name === 'android_download_control') return { items: [], settings: { auto_liked: false, wifi_only: true, auto_cleanup: true, quota_bytes: 5368709120 }, ready_count: 0, saved_bytes: 0, total: 0, next_offset: null }
        if (name === 'android_playback_snapshot') return { loaded: true, queue_id: 'empty', revision: 0, sequence: 0, size: 0, current: null, position_ms: 0, duration_ms: 0, playing: false, play_when_ready: false, buffering: false, shuffle: false, repeat: 0, error: null, items: [], next_offset: null }
        if (name === 'android_sync_collection_page' || name === 'android_sync_playlist_list') return { items: [], next_offset: null }
        if (name === 'android_sync_catalog_page') return { items: [], next_key: null }
        if (name === 'android_personal') return { items: [], has_more: false }
        throw new Error(`unimplemented ${name}`)
      },
    })
  })
  async function general() {
    await page.getByRole('button', { name: 'Settings', exact: true }).click()
    await page.getByRole('button', { name: /General settings/ }).click()
    await expect(page.getByRole('heading', { name: 'General settings' })).toBeVisible()
  }
  await page.goto('/')
  await general()
  const reset = page.getByRole('button', { name: 'Restore default', exact: true })
  await expect(reset).toHaveCount(0)
  const picker = page.locator('input[type=file]')
  await picker.setInputFiles({ name: 'invalid.png', mimeType: 'image/png', buffer: Buffer.from('not a PNG') })
  await expect(page.getByRole('alert')).toBeVisible()
  const png = await page.evaluate(() => {
    const canvas = document.createElement('canvas')
    canvas.width = canvas.height = 32
    const context = canvas.getContext('2d')!
    context.fillStyle = '#354a82'
    context.fillRect(0, 0, 32, 32)
    return canvas.toDataURL('image/png').split(',')[1]!
  })
  await picker.setInputFiles({ name: 'fixture.png', mimeType: 'image/png', buffer: Buffer.from(png, 'base64') })
  const background = page.locator('[data-ambient-background] img').last()
  await expect.poll(() => background.getAttribute('src')).toMatch(/^data:image\/png;base64,/)
  await expect(reset).toBeVisible()
  await page.screenshot({ animations: 'disabled', path: info.outputPath('mobile-custom-background.png') })
  await page.reload()
  await general()
  await expect.poll(() => background.getAttribute('src')).toMatch(/^data:image\/png;base64,/)
  await reset.click()
  await expect.poll(() => background.getAttribute('src')).not.toMatch(/^data:image\//)
  await expect(reset).toHaveCount(0)
  await expect(page.locator('#mobile-track-backdrop')).toHaveAttribute('aria-checked', 'false')
  await expect(page.locator('#mobile-collection-backdrop')).toHaveAttribute('aria-checked', 'false')
  await page.screenshot({ animations: 'disabled', path: info.outputPath('mobile-default-background.png') })
  const language = page.getByRole('combobox', { name: 'Language' })
  await language.click()
  await page.getByRole('option', { name: 'Русский' }).click()
  await expect(page.getByRole('heading', { name: 'Общие настройки' })).toBeVisible()
})
