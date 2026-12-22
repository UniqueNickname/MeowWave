import { expect, test } from '@playwright/test'

for (const variant of [
  { width: 1360, locale: 'en', theme: 'dark', role: 'admin', title: 'AI assistant', enabled: 'Use AI for matching', saved: 'Settings saved', checkOk: 'Connection established, answered in 42 ms.' },
  { width: 750, locale: 'ru', theme: 'light', role: 'admin', title: 'ИИ-помощник', enabled: 'Использовать ИИ для сопоставления', saved: 'Настройки сохранены', checkOk: 'Соединение установлено, ответ за 42 мс.' },
  { width: 750, locale: 'en', theme: 'light', role: 'user', title: 'AI assistant', enabled: '', saved: '', checkOk: '' },
]) {
  test(`ai settings: ${variant.role}, ${variant.locale}, ${variant.theme}`, async ({ page }, info) => {
    test.setTimeout(30_000)
    await page.addInitScript(({ locale, theme, role }) => {
      localStorage.setItem('meowwave.theme', theme)
      localStorage.setItem('meowwave.locale', locale)
      Reflect.set(window, 'isTauri', true)
      const account = { id: 'fixture-user', username: 'Listener', role, status: 'active', version: 1 }
      let version = 1
      let config: { enabled: boolean, base_url: string | null, api_key: string | null, model: string | null } = {
        enabled: false, base_url: null, api_key: '••••4f2a', model: null,
      }
      let reads = 0
      let checks = 0
      Reflect.set(window, 'aiReadCount', () => reads)
      Reflect.set(window, 'aiCheckCount', () => checks)
      Reflect.set(window, '__TAURI_INTERNALS__', {
        async invoke(name: string, args?: { change?: { action: string, version: number, config?: typeof config }, config?: typeof config }) {
          if (name === 'native_runtime') return { platform: 'windows', version: '0.1.0' }
          if (name === 'auth_connect' || name === 'auth_profile') return account
          if (name === 'ai_admin_read') {
            reads++
            return { version, config: structuredClone(config) }
          }
          if (name === 'ai_admin_save') {
            const change = args?.change
            if (!change) throw new Error('VALIDATION')
            if (change.version !== version) throw new Error('SYNC_CONFLICT')
            const saved = change.action === 'reset' ? null : change.config
            if (!saved) config = { enabled: false, base_url: null, api_key: null, model: null }
            else {
              config = {
                ...saved,
                api_key: saved.api_key?.startsWith('•') ? config.api_key : saved.api_key,
              }
            }
            return { version: ++version }
          }
          if (name === 'ai_admin_check') {
            checks++
            return { ok: true, latency_ms: 42 }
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
    await page.setViewportSize({ width: variant.width, height: 900 })
    await page.goto('/')
    await page.locator('#open-settings').click()
    if (variant.role !== 'admin') {
      await expect(page.locator('#open-ai-settings')).toHaveCount(0)
      await page.evaluate(() => { location.hash = '/settings/ai' })
      await expect(page).toHaveURL(/#\/settings$/)
      expect(await page.evaluate(() => Reflect.get(window, 'aiReadCount')())).toBe(0)
      return
    }
    await page.locator('#open-ai-settings').click()
    await expect(page).toHaveURL(/#\/settings\/ai$/)
    const section = page.locator(`section[aria-label="${variant.title}"]`)
    await expect(section).toBeVisible()
    expect(await page.evaluate(() => Reflect.get(window, 'aiReadCount')())).toBe(1)
    const enabled = section.locator('#ai-enabled')
    await expect(enabled).toHaveAttribute('aria-checked', 'false')
    const save = section.locator('#ai-save')
    await expect(save).toBeDisabled()
    await enabled.click()
    await expect(enabled).toHaveAttribute('aria-checked', 'true')
    await expect(save).toBeDisabled()
    await enabled.click()
    // The masked key echo keeps the stored key; editing the model is enough to save.
    await expect(section.locator('#ai-api-key')).toHaveValue('••••4f2a')
    await section.locator('#ai-model').fill('llama3.1:14b')
    await expect(save).toBeEnabled()
    await section.locator('#ai-check').click()
    await expect(section.getByRole('status').filter({ hasText: variant.checkOk })).toBeVisible()
    expect(await page.evaluate(() => Reflect.get(window, 'aiCheckCount')())).toBe(1)
    await save.click()
    await expect(section.getByRole('status').filter({ hasText: variant.saved })).toBeVisible()
    await expect(section.locator('#ai-model')).toHaveValue('llama3.1:14b')
    await expect(section.locator('#ai-api-key')).toHaveValue('••••4f2a')
    await expect(section.locator('#ai-enabled')).toHaveAttribute('aria-checked', 'false')
    await section.locator('#ai-base-url').fill('http://127.0.0.1:3273/v1')
    await expect(section.locator('#ai-api-key')).toHaveValue('')
    await expect(section.getByRole('status').filter({ hasText: variant.checkOk })).toHaveCount(0)
    await page.screenshot({ path: info.outputPath(`ai-settings-${variant.locale}-${variant.theme}.png`), fullPage: true })
    expect(await page.locator('main').first().evaluate(el => el.scrollWidth <= el.clientWidth + 1)).toBe(true)
  })
}