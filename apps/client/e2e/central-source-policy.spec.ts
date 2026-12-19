import { expect, test } from '@playwright/test'

for (const variant of [
  { width: 1360, locale: 'en', theme: 'dark', role: 'admin', title: 'Data sources', saved: 'Settings saved' },
  { width: 750, locale: 'ru', theme: 'light', role: 'admin', title: 'Источники данных', saved: 'Настройки источников сохранены' },
  { width: 750, locale: 'en', theme: 'light', role: 'user', title: 'Settings', saved: '' },
]) {
  test(`data source policy: ${variant.role}, ${variant.locale}, ${variant.theme}`, async ({ page }, info) => {
    await page.addInitScript(({ locale, theme, role }) => {
      localStorage.setItem('meowwave.theme', theme)
      localStorage.setItem('meowwave.locale', locale)
      Reflect.set(window, 'isTauri', true)
      const account = { id: 'fixture-user', username: 'Listener', role, status: 'active', version: 1 }
      const effective = [
        { operation: 'metadata', source: 'musicbrainz', enabled: true, priority: 100 },
        { operation: 'metadata', source: 'deezer', enabled: false, priority: 100 },
        { operation: 'artwork', source: 'cover_art_archive', enabled: true, priority: 100 },
      ]
      const registry = effective.map(rule => ({
        id: rule.source,
        admissions: [{ operation: rule.operation, surface: 'server' }],
        declared_domains: [`${rule.source}.example`],
      }))
      let rules: typeof effective = []
      let version = 1
      let reads = 0
      let writes = 0
      Reflect.set(window, 'sourceReadCount', () => reads)
      Reflect.set(window, 'sourceWriteCount', () => writes)
      Reflect.set(window, 'changeSourceVersion', () => ++version)
      Reflect.set(window, '__TAURI_INTERNALS__', {
        async invoke(name: string, args?: { change?: { version: number; rules: typeof rules }; requestId?: string }) {
          if (name === 'native_runtime') return { platform: 'windows', version: '0.1.0' }
          if (name === 'auth_connect' || name === 'auth_profile') return account
          if (name === 'source_policy_admin_read') {
            reads++
            return { version, registry, rules, effective: effective.map((rule) => {
              const override = rules.find(saved => saved.source === rule.source && saved.operation === rule.operation)
              return override ? { ...override, enabled: rule.enabled && override.enabled } : rule
            }) }
          }
          if (name === 'source_policy_admin_write') {
            writes++
            if (args?.change?.version !== version) throw new Error('SYNC_CONFLICT')
            if (!args.requestId) throw new Error('VALIDATION')
            rules = structuredClone(args.change.rules)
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
    await page.setViewportSize({ width: variant.width, height: 900 })
    await page.goto('/')
    await page.locator('#open-settings').click()
    if (variant.role !== 'admin') {
      await expect(page.locator('#open-central-source-settings')).toHaveCount(0)
      await page.evaluate(() => { location.hash = '/settings/data-sources' })
      await expect(page).toHaveURL(/#\/settings$/)
      expect(await page.evaluate(() => Reflect.get(window, 'sourceReadCount')())).toBe(0)
      return
    }
    await page.locator('#open-central-source-settings').click()
    await expect(page).toHaveURL(/#\/settings\/data-sources$/)
    await expect(page.getByRole('heading', { name: variant.title, exact: true })).toBeVisible()
    const metadata = page.locator('section[aria-labelledby="central-source-metadata-title"]')
    const up = metadata.locator('#central-source-deezer-metadata-up')
    const toggled = metadata.locator('#central-source-deezer-metadata')
    const save = page.locator('#save-central-source-policy')
    await expect(toggled).toHaveAttribute('aria-checked', 'true')
    await expect(up).toBeEnabled()
    await up.focus()
    await page.keyboard.press('Enter')
    await expect(toggled).toBeFocused()
    await page.keyboard.press('Space')
    await expect(toggled).toHaveAttribute('aria-checked', 'false')
    await save.click()
    await expect(page.getByRole('status').filter({ hasText: variant.saved })).toBeVisible()
    await expect(metadata.getByRole('listitem').first()).toContainText('Deezer')
    await page.locator('#settings-directory-back').click()
    await page.locator('#open-central-source-settings').click()
    await expect(toggled).toHaveAttribute('aria-checked', 'false')
    await expect(metadata.getByRole('listitem').first()).toContainText('Deezer')
    await toggled.click()
    await page.evaluate(() => Reflect.get(window, 'changeSourceVersion')())
    await save.click()
    await expect(page.getByRole('alert')).toBeVisible()
    await expect(save).toBeDisabled()
    const writes = await page.evaluate(() => Reflect.get(window, 'sourceWriteCount')())
    await page.locator('#reload-central-source-policy').click()
    await expect(page.getByRole('alert')).toHaveCount(0)
    await expect(toggled).toHaveAttribute('aria-checked', 'false')
    expect(await page.evaluate(() => Reflect.get(window, 'sourceWriteCount')())).toBe(writes)
    await page.locator('summary').filter({ hasText: 'MusicBrainz' }).click()
    await expect(page.getByText('musicbrainz.example')).toBeVisible()
    expect(await page.locator('main').first().evaluate(el => el.scrollWidth <= el.clientWidth + 1)).toBe(true)
    await page.locator("#workspace-heading").scrollIntoViewIfNeeded()
    await page.screenshot({ path: info.outputPath('central-source-policy.png'), fullPage: true })
    if (variant.locale === "ru") {
      await page.setViewportSize({ width: 320, height: 540 })
      const content = page.getByRole("region", { name: variant.title, exact: true })
      expect(await content.evaluate(el => el.scrollWidth <= el.clientWidth + 1)).toBe(true)
      await page.screenshot({ path: info.outputPath("central-source-policy-minimum.png") })
    }
  })
}
