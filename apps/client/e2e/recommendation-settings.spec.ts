import { expect, test } from '@playwright/test'

for (const variant of [
  { theme: 'dark', locale: 'en', width: 1360, role: 'admin', heading: 'Recommendations', offline: 'The server is offline.', save: 'Save settings', saved: 'Settings saved', reset: 'Reset to defaults', cancel: 'Cancel' },
  { theme: 'light', locale: 'ru', width: 750, role: 'admin', heading: 'Рекомендации', offline: 'Сервер недоступен.', save: 'Сохранить настройки', saved: 'Настройки сохранены', reset: 'Сбросить к исходным', cancel: 'Отмена' },
  { theme: 'dark', locale: 'en', width: 1360, role: 'user', heading: 'Settings', offline: '', save: '', saved: '', reset: '', cancel: '' },
]) {
  test(`recommendation settings: ${variant.role} ${variant.locale} ${variant.theme}`, async ({ page }, info) => {
    await page.addInitScript(({ theme, locale, role }) => {
      localStorage.setItem('meowwave.theme', theme)
      localStorage.setItem('meowwave.locale', locale)
      Reflect.set(window, 'isTauri', true)
      const generation = { daily_size: 50, daily_familiar_pct: 60, thematic_size: 40, thematic_count: 6, thematic_familiar_pct: 10, weekly_home_size: 10, acoustic_size: 40, acoustic_count: 5, acoustic_familiar_pct: 30, discovery_size: 40, forgotten_size: 40, radio_size: 50, radio_familiar_pct: 20 }
      const make = () => ({
        rules: ['prepare', 'daily_mix', 'weekly_releases', 'thematic', 'acoustic', 'discovery', 'forgotten', 'radio_recording', 'radio_artist'].map((kind, i) => ({
          kind, timezone: null, enabled: true,
          local_time: ['04:50', null, '05:05', '05:10', '05:15', '05:20', '05:25', '05:30', '05:30'][i],
          interval_days: [1, 1, 1, 3, 3, 3, 7, 3, 3][i],
        })),
        dispatch: { max_concurrent: 1, pause_ms: 0 }, freshness: { recording: 3, artist: 3 }, generation: null,
      })
      let config = make()
      let reads = 0
      let version = 1
      const account = { id: 'fixture-user', username: 'Listener', role, status: 'active', version: 1 }
      Reflect.set(window, 'getRecAdminReads', () => reads)
      Reflect.set(window, '__TAURI_INTERNALS__', {
        async invoke(name: string, args?: Record<string, unknown>) {
          if (name === 'native_runtime') return { platform: 'windows', version: '0.1.0' }
          if (name === 'auth_connect' || name === 'auth_profile') return account
          if (name === 'recommendation_admin_read') {
            if (++reads === 1) throw new Error('SERVER_UNREACHABLE')
            return {
              version, config: structuredClone(config), effective_generation: config.generation ?? generation,
              server_timezone: 'Asia/Omsk', server_time: '05:00',
              timing: { daily_mix: { next_due: '2026-12-19T23:00:00Z', last_success: '2026-12-18T23:00:00Z' } },
              channels: { catalog: 'not_allowed', catalog_allowed: false, local_import_allowed: true, catalog_signals: 'not_allowed', embedding_signals: 'available', embeat_model: 'not_integrated' },
            }
          }
          if (name === 'recommendation_admin_save') {
            const change = args?.change as { action: string; version: number; config: ReturnType<typeof make> }
            if (change.version !== version) throw new Error('SYNC_CONFLICT')
            config = change.action === 'reset' ? make() : change.config
            return { version: ++version }
          }
          if (name === 'followed_artists' || name === 'download_queue') return []
          if (name === 'playlist_page' || name === 'catalog_page' || name === 'recommendations' || name === 'recommendation_cached') return { items: [], next_cursor: null }
          if (name === 'import_jobs') return { scope: 'fixture', jobs: [] }
          if (name === 'download_inventory_snapshot') return { revision: 'fixture', preview_total: 0, items: [] }
          if (name === 'audio_control') return { generation: 1, title: null, state: 'idle', position_ms: 0, can_seek: false, volume: 0.5 }
          return null
        },
        transformCallback() { return 0 },
      })
    }, variant)
    await page.setViewportSize({ width: variant.width, height: 950 })
    await page.goto('/')
    await page.locator('#open-settings').click()
    if (variant.role !== 'admin') {
      await expect(page.locator('#open-recommendation-settings')).toHaveCount(0)
      await page.evaluate(() => { location.hash = '/settings/recommendations' })
      await expect(page).toHaveURL(/#\/settings$/)
      expect(await page.evaluate(() => Reflect.get(window, 'getRecAdminReads')())).toBe(0)
      return
    }
    await page.locator('#open-recommendation-settings').click()
    await expect(page).toHaveURL(/#\/settings\/recommendations$/)
    await expect(page.getByRole('heading', { name: variant.heading, exact: true })).toBeVisible()
    await expect(page.getByRole('alert')).toContainText(variant.offline)
    const panel = page.getByRole('region', { name: variant.heading, exact: true })
    await panel.getByRole('button').click()
    const field = panel.locator('#rec-days-daily_mix')
    await expect(field).toHaveValue('1')
    await expect(panel.getByRole('button', { name: variant.save })).toBeDisabled()
    await field.fill('91')
    await expect(panel.getByRole('button', { name: variant.save })).toBeDisabled()
    await field.fill('2')
    await panel.getByRole('button', { name: variant.save }).click()
    await expect(panel.getByRole('status')).toHaveText(variant.saved)
    await panel.getByRole('button', { name: variant.reset }).click()
    const dialog = page.getByRole('dialog', { name: variant.reset })
    await expect(dialog).toBeVisible()
    await dialog.getByRole('button', { name: variant.cancel }).click()
    await expect(field).toHaveValue('2')
    await page.screenshot({ path: info.outputPath(`recommendation-settings-${variant.locale}.png`) })
  })
}
